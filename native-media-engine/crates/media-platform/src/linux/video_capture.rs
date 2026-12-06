//! Explicit capture from a PipeWire video source node.
//!
//! This path accepts mapped raw frames and retains PipeWire storage through
//! native frame leases. DMA-BUF descriptors are surfaced for a validated GPU
//! importer; current consumers can read the CPU-visible mapping without a
//! payload copy.

use std::{
    cell::{RefCell, UnsafeCell},
    os::fd::OwnedFd,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::linux_model::{
    PipeWireFailureKind, PipeWireVideoRecoveryAction, choose_pipewire_video_recovery,
};
use crossbeam_queue::ArrayQueue;
use pipewire as pw;
use pw::{properties::properties, spa};
use superiorteams_media_core::{
    frame::{
        Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
        VideoFrameMetadata, VideoPlaneLayout,
    },
    video_queue::VideoFrameQueue,
};

use super::audio_capture::{
    PipeWireTimestampSource, resolve_pipewire_capture_timestamp, sample_pipewire_graph_time,
};
use super::permissions::LinuxCameraAccessGrant;
use super::screencast::{
    LinuxDmaBufPlaneDescriptor, NativeDmaBufPlaneDescriptor, PipeWireBufferDataCounts,
    PipeWireMemoryType, classify_pipewire_memory_type,
};

// Leave room in PipeWire's bounded native buffer pool so a slow consumer does
// not hold every source buffer while the producer is still sending frames.
const VIDEO_FRAME_QUEUE_CAPACITY: usize = 2;
const VIDEO_BUFFER_COUNT: usize = 8;
const VIDEO_STREAM_START_TIMEOUT: Duration = Duration::from_secs(5);

/// Build an owned frame from mapped PipeWire data chunks. Packed formats use
/// one data chunk; NV12/P010 accept either one combined allocation or two
/// separately addressed plane chunks.
pub fn copy_pipewire_video_frame(
    sequence: u64,
    timestamp_ns: u64,
    source_format: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
    source_planes: &[(&[u8], u32, u32, i32)],
) -> Result<VideoFrame, super::screencast::PipeWireVideoFrameError> {
    use super::screencast::{PipeWireVideoFrameError as Error, copy_pipewire_packed_video_frame};

    match source_format {
        spa::param::video::VideoFormat::BGRx
        | spa::param::video::VideoFormat::BGRA
        | spa::param::video::VideoFormat::RGBx
        | spa::param::video::VideoFormat::RGBA
        | spa::param::video::VideoFormat::YUY2 => {
            if source_planes.len() != 1 {
                return Err(Error::InvalidPlaneCount {
                    expected: 1,
                    actual: source_planes.len(),
                });
            }
            let (source, offset, size, stride) = source_planes[0];
            copy_pipewire_packed_video_frame(
                sequence,
                timestamp_ns,
                source_format,
                width,
                height,
                source,
                offset,
                size,
                stride,
            )
        }
        spa::param::video::VideoFormat::NV12 | spa::param::video::VideoFormat::P010_10LE => {
            if width == 0 || height == 0 {
                return Err(Error::EmptyDimensions);
            }
            if source_planes.len() != 1 && source_planes.len() != 2 {
                return Err(Error::InvalidPlaneCount {
                    expected: 2,
                    actual: source_planes.len(),
                });
            }
            let pixel_format = if source_format == spa::param::video::VideoFormat::NV12 {
                PixelFormat::Nv12
            } else {
                PixelFormat::P010
            };
            let bit_depth = if pixel_format == PixelFormat::P010 {
                10
            } else {
                8
            };
            let plane_rows = [
                usize::try_from(height).map_err(|_| Error::EmptyDimensions)?,
                usize::try_from(height / 2 + height % 2).map_err(|_| Error::EmptyDimensions)?,
            ];
            let mut owned_bytes = Vec::new();
            let mut layouts = Vec::with_capacity(2);
            if source_planes.len() == 1 {
                let (source, offset, size, stride) = source_planes[0];
                let row_stride = usize::try_from(stride)
                    .ok()
                    .filter(|stride| *stride > 0)
                    .ok_or(Error::InvalidStride(stride))?;
                let start = usize::try_from(offset).map_err(|_| Error::ChunkOutOfBounds)?;
                let end = start
                    .checked_add(usize::try_from(size).map_err(|_| Error::ChunkOutOfBounds)?)
                    .ok_or(Error::ChunkOutOfBounds)?;
                let payload = source.get(start..end).ok_or(Error::ChunkOutOfBounds)?;
                let chroma_offset = row_stride
                    .checked_mul(plane_rows[0])
                    .ok_or(Error::ChunkOutOfBounds)?;
                layouts.push(VideoPlaneLayout {
                    offset: Some(0),
                    row_stride,
                    rows: plane_rows[0],
                });
                layouts.push(VideoPlaneLayout {
                    offset: Some(chroma_offset),
                    row_stride,
                    rows: plane_rows[1],
                });
                owned_bytes.extend_from_slice(payload);
            } else {
                for (index, (source, offset, size, stride)) in
                    source_planes.iter().copied().enumerate()
                {
                    let row_stride = usize::try_from(stride)
                        .ok()
                        .filter(|stride| *stride > 0)
                        .ok_or(Error::InvalidStride(stride))?;
                    let start = usize::try_from(offset).map_err(|_| Error::ChunkOutOfBounds)?;
                    let end = start
                        .checked_add(usize::try_from(size).map_err(|_| Error::ChunkOutOfBounds)?)
                        .ok_or(Error::ChunkOutOfBounds)?;
                    let payload = source.get(start..end).ok_or(Error::ChunkOutOfBounds)?;
                    let plane_offset = owned_bytes.len();
                    layouts.push(VideoPlaneLayout {
                        offset: Some(plane_offset),
                        row_stride,
                        rows: plane_rows[index],
                    });
                    owned_bytes.extend_from_slice(payload);
                }
            }
            let format = VideoFormat {
                pixel_format,
                width,
                height,
                planes: layouts,
                colorimetry: Colorimetry::default(),
                bit_depth,
            };
            format
                .validate(Some(owned_bytes.len()))
                .map_err(Error::InvalidFrame)?;
            VideoFrame::from_cpu(
                VideoFrameMetadata {
                    sequence,
                    timestamp_ns,
                    clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
                    format,
                },
                std::sync::Arc::from(owned_bytes),
            )
            .map_err(Error::InvalidFrame)
        }
        _ => Err(Error::UnsupportedFormat(source_format.as_raw())),
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u32)]
pub enum LinuxPipeWireVideoFrameFailureStage {
    #[default]
    MissingBuffer = 1,
    InvalidPlaneCount,
    MissingChunk,
    CorruptedChunk,
    UnsupportedMemoryType,
    InvalidDmaBufDescriptor,
    InvalidPlaneData,
    PlaneOutsideBuffer,
    UnsupportedVideoFormat,
    TruncatedCombinedFrame,
    TruncatedPlane,
    InvalidVideoFrameFormat,
    MissingNativeBufferSlot,
    BufferSlotStillLeased,
    VideoFrameCreation,
}

fn video_frame_failure_stage_from_code(code: u32) -> Option<LinuxPipeWireVideoFrameFailureStage> {
    match code {
        1 => Some(LinuxPipeWireVideoFrameFailureStage::MissingBuffer),
        2 => Some(LinuxPipeWireVideoFrameFailureStage::InvalidPlaneCount),
        3 => Some(LinuxPipeWireVideoFrameFailureStage::MissingChunk),
        4 => Some(LinuxPipeWireVideoFrameFailureStage::CorruptedChunk),
        5 => Some(LinuxPipeWireVideoFrameFailureStage::UnsupportedMemoryType),
        6 => Some(LinuxPipeWireVideoFrameFailureStage::InvalidDmaBufDescriptor),
        7 => Some(LinuxPipeWireVideoFrameFailureStage::InvalidPlaneData),
        8 => Some(LinuxPipeWireVideoFrameFailureStage::PlaneOutsideBuffer),
        9 => Some(LinuxPipeWireVideoFrameFailureStage::UnsupportedVideoFormat),
        10 => Some(LinuxPipeWireVideoFrameFailureStage::TruncatedCombinedFrame),
        11 => Some(LinuxPipeWireVideoFrameFailureStage::TruncatedPlane),
        12 => Some(LinuxPipeWireVideoFrameFailureStage::InvalidVideoFrameFormat),
        13 => Some(LinuxPipeWireVideoFrameFailureStage::MissingNativeBufferSlot),
        14 => Some(LinuxPipeWireVideoFrameFailureStage::BufferSlotStillLeased),
        15 => Some(LinuxPipeWireVideoFrameFailureStage::VideoFrameCreation),
        _ => None,
    }
}

fn record_first_video_frame_failure(
    stats: &CaptureStats,
    failure: LinuxPipeWireVideoFrameFailureStage,
) {
    let _ = stats.first_frame_copy_failure.compare_exchange(
        0,
        failure as u32,
        Ordering::Relaxed,
        Ordering::Relaxed,
    );
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LinuxPipeWireVideoCaptureMetrics {
    pub stream_node_id: u32,
    pub recovery_attempts: u64,
    pub frames_received: u64,
    pub payload_bytes_received: u64,
    pub cpu_copy_bytes: u64,
    pub cpu_frames_copied: u64,
    /// CPU-mapped source payload delivered without a Vulkan image import; this does not imply a payload copy.
    pub cpu_mapped_frames: u64,
    pub cpu_mapped_bytes: u64,
    pub native_buffers_held: u64,
    pub native_buffers_released: u64,
    pub release_queue_overflows: u64,
    pub empty_buffer_callbacks: u64,
    pub frame_copy_failures: u64,
    pub first_frame_copy_failure: Option<LinuxPipeWireVideoFrameFailureStage>,
    pub malformed_buffers: u64,
    pub queue_dropped_oldest: u64,
    pub timestamp_metadata_buffers: u64,
    /// Capture timestamps normalized using PipeWire graph time and stream delay.
    pub timestamp_pipewire_clock_buffers: u64,
    /// Frames timestamped by the host monotonic clock because graph time was stale or invalid.
    pub timestamp_host_monotonic_fallback_buffers: u64,
    pub timestamp_fallbacks: u64,
    pub width: u32,
    pub height: u32,
    pub video_format_raw: u32,
    pub buffer_data: PipeWireBufferDataCounts,
}

pub struct LinuxPipeWireVideoCaptureResult {
    pub metrics: LinuxPipeWireVideoCaptureMetrics,
    pub frames: Vec<VideoFrame>,
}

#[derive(Debug)]
enum PipeWireVideoSessionFailure {
    Setup(String),
    FailedBeforeFirstFrame(String),
    NoFrames(String),
    StreamInterrupted(String),
}

impl PipeWireVideoSessionFailure {
    fn kind(&self) -> PipeWireFailureKind {
        match self {
            Self::Setup(_) => PipeWireFailureKind::SetupFailed,
            Self::FailedBeforeFirstFrame(_) => PipeWireFailureKind::FailedBeforeFirstFrame,
            Self::NoFrames(_) => PipeWireFailureKind::NoFrames,
            Self::StreamInterrupted(_) => PipeWireFailureKind::StreamInterrupted,
        }
    }
}

impl From<String> for PipeWireVideoSessionFailure {
    fn from(reason: String) -> Self {
        Self::Setup(reason)
    }
}

impl From<&str> for PipeWireVideoSessionFailure {
    fn from(reason: &str) -> Self {
        Self::Setup(reason.to_owned())
    }
}

impl std::fmt::Display for PipeWireVideoSessionFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Setup(reason)
            | Self::FailedBeforeFirstFrame(reason)
            | Self::NoFrames(reason)
            | Self::StreamInterrupted(reason) => formatter.write_str(reason),
        }
    }
}

/// A camera stream request that consumes permission granted by the XDG Camera
/// portal and captures through its restricted PipeWire remote.
#[derive(Debug)]
pub struct LinuxPortalCameraCaptureRequest {
    pub duration: Duration,
    pub target_object: String,
    pub access: LinuxCameraAccessGrant,
}

#[derive(Default)]
struct CaptureStats {
    stream_node_id: AtomicU32,
    stream_state: AtomicU32,
    stream_interrupted: AtomicBool,
    stream_failed: AtomicBool,
    stream_error: Mutex<Option<String>>,
    frames_received: AtomicU64,
    payload_bytes_received: AtomicU64,
    cpu_copy_bytes: AtomicU64,
    cpu_frames_copied: AtomicU64,
    cpu_mapped_frames: AtomicU64,
    cpu_mapped_bytes: AtomicU64,
    native_buffers_held: AtomicU64,
    native_buffers_released: AtomicU64,
    release_queue_overflows: AtomicU64,
    empty_buffer_callbacks: AtomicU64,
    frame_copy_failures: AtomicU64,
    first_frame_copy_failure: AtomicU32,
    malformed_buffers: AtomicU64,
    timestamp_metadata_buffers: AtomicU64,
    timestamp_pipewire_clock_buffers: AtomicU64,
    timestamp_host_monotonic_fallback_buffers: AtomicU64,
    timestamp_fallbacks: AtomicU64,
    sequence: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
    video_format_raw: AtomicU32,
    invalid_buffers: AtomicU64,
    mem_ptr_buffers: AtomicU64,
    mem_fd_buffers: AtomicU64,
    dma_buf_buffers: AtomicU64,
    mem_id_buffers: AtomicU64,
    unknown_buffers: AtomicU64,
    first_unknown_type: AtomicU32,
}

struct StreamUserData {
    negotiated_format: spa::param::video::VideoInfoRaw,
    stats: Arc<CaptureStats>,
    frames: Arc<VideoFrameQueue>,
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding_buffers: Arc<AtomicUsize>,
    native_buffers: Arc<AtomicUsize>,
    capture_started: Instant,
}

#[derive(Clone, Copy, Default)]
struct NativePlaneView {
    data: usize,
    length: usize,
    row_stride: usize,
    rows: usize,
    dma_buf: Option<NativeDmaBufPlaneDescriptor>,
}

#[derive(Clone, Copy, Default)]
struct NativeFrameView {
    planes: [NativePlaneView; 2],
    plane_count: usize,
}

/// PipeWire frame storage retained by `VideoFrame` leases. The pointers refer
/// to mapped PipeWire-owned buffers and are valid only while a frame lease is
/// held; the owning worker requeues the buffer after the final lease drops.
pub struct LinuxPipeWireNativeVideoFrame {
    view: UnsafeCell<NativeFrameView>,
    buffer_id: usize,
    leases: AtomicUsize,
    release_queue: Arc<ArrayQueue<usize>>,
    stats: Arc<CaptureStats>,
    outstanding_buffers: Arc<AtomicUsize>,
}

impl LinuxPipeWireNativeVideoFrame {
    fn new(
        buffer_id: usize,
        release_queue: Arc<ArrayQueue<usize>>,
        stats: Arc<CaptureStats>,
        outstanding_buffers: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            view: UnsafeCell::new(NativeFrameView::default()),
            buffer_id,
            leases: AtomicUsize::new(0),
            release_queue,
            stats,
            outstanding_buffers,
        }
    }

    /// Return one mapped plane while the caller retains the corresponding
    /// `VideoFrame`. The returned slice borrows this native frame resource.
    pub fn plane_bytes(&self, index: usize) -> Option<&[u8]> {
        // SAFETY: a live VideoFrame lease prevents this buffer from being
        // requeued and the worker updates the view only with zero leases.
        let view = unsafe { *self.view.get() };
        let plane = *view
            .planes
            .get(index)
            .filter(|_| index < view.plane_count)?;
        if plane.data == 0 {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(plane.data as *const u8, plane.length) })
    }

    pub fn plane_row_stride(&self, index: usize) -> Option<usize> {
        // SAFETY: immutable while any VideoFrame lease exists.
        let view = unsafe { *self.view.get() };
        view.planes
            .get(index)
            .filter(|_| index < view.plane_count)
            .map(|plane| plane.row_stride)
    }

    pub fn plane_count(&self) -> usize {
        // SAFETY: the view is immutable while any VideoFrame lease exists.
        unsafe { (*self.view.get()).plane_count }
    }

    pub fn dma_buf_plane(&self, index: usize) -> Option<LinuxDmaBufPlaneDescriptor<'_>> {
        let view = unsafe { &*self.view.get() };
        view.planes
            .get(index)
            .filter(|_| index < view.plane_count)
            .and_then(|plane| plane.dma_buf.as_ref())
            .map(|native| LinuxDmaBufPlaneDescriptor { native })
    }

    /// # Safety
    /// The PipeWire buffer must be dequeued and this slot must have no frame
    /// leases; the process callback enforces both conditions.
    unsafe fn update(&self, view: NativeFrameView) {
        // SAFETY: guaranteed by the caller's owner-only buffer lease.
        unsafe { *self.view.get() = view };
    }
}

// SAFETY: PipeWire will not mutate or reuse a dequeued buffer until the worker
// requeues it after all VideoFrame leases have been released.
unsafe impl Send for LinuxPipeWireNativeVideoFrame {}
unsafe impl Sync for LinuxPipeWireNativeVideoFrame {}

impl NativeFrameResource for LinuxPipeWireNativeVideoFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::Opaque
    }

    fn device_identity(&self) -> Option<&str> {
        None
    }

    fn debug_label(&self) -> &str {
        "PipeWire mapped video buffer"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn retain_lease(&self) {
        if self.leases.fetch_add(1, Ordering::AcqRel) == 0 {
            self.outstanding_buffers.fetch_add(1, Ordering::AcqRel);
            self.stats
                .native_buffers_held
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    fn release_lease(&self) {
        if self.leases.fetch_sub(1, Ordering::AcqRel) != 1 {
            return;
        }
        if self.release_queue.push(self.buffer_id).is_err() {
            self.stats
                .release_queue_overflows
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct DequeuedPipeWireVideoBuffer<'a> {
    stream: &'a pw::stream::Stream,
    buffer_id: usize,
    retained: bool,
}

impl<'a> DequeuedPipeWireVideoBuffer<'a> {
    fn dequeue(stream: &'a pw::stream::Stream) -> Option<Self> {
        // SAFETY: the guard returns this buffer unless ownership is transferred
        // to a native VideoFrame lease.
        let buffer = unsafe { stream.dequeue_raw_buffer() };
        (!buffer.is_null()).then_some(Self {
            stream,
            buffer_id: buffer as usize,
            retained: false,
        })
    }

    fn raw(&self) -> *mut pw::sys::pw_buffer {
        self.buffer_id as *mut pw::sys::pw_buffer
    }

    fn retain(&mut self) {
        self.retained = true;
    }
}

impl Drop for DequeuedPipeWireVideoBuffer<'_> {
    fn drop(&mut self) {
        if !self.retained {
            // SAFETY: this buffer was dequeued from this still-live stream.
            unsafe { self.stream.queue_raw_buffer(self.raw()) };
        }
    }
}

/// Capture packed frames from a named PipeWire `Video/Source` node.
///
/// Starting this function opens an explicit capture stream against the
/// supplied node name, object serial, or node id. It does not invoke a portal
/// or enumerate/select cameras on the caller's behalf.
pub fn capture_pipewire_video(
    duration: Duration,
    target_object: &str,
) -> Result<LinuxPipeWireVideoCaptureResult, String> {
    capture_pipewire_video_inner(duration, target_object, None)
}

/// Captures a camera source using the PipeWire remote granted by XDG Camera.
/// The FD is consumed by `pw_context_connect_fd`, so this access grant cannot
/// be reused to open an unrelated unrestricted PipeWire connection.
pub fn capture_pipewire_video_with_camera_access(
    request: LinuxPortalCameraCaptureRequest,
) -> Result<LinuxPipeWireVideoCaptureResult, String> {
    capture_pipewire_video_inner(
        request.duration,
        &request.target_object,
        Some(request.access.into_pipewire_remote()),
    )
}

fn capture_pipewire_video_inner(
    duration: Duration,
    target_object: &str,
    remote_fd: Option<OwnedFd>,
) -> Result<LinuxPipeWireVideoCaptureResult, String> {
    if duration.is_zero() {
        return Err("PipeWire video capture duration must be greater than zero".into());
    }
    let target_object = target_object.trim();
    if target_object.is_empty() {
        return Err("PipeWire video target must be a node id, object serial, or node name".into());
    }

    let (sender, receiver) = mpsc::sync_channel(1);
    let target_object = target_object.to_owned();
    thread::Builder::new()
        .name("superiorteams-pipewire-video".to_owned())
        .spawn(move || capture_pipewire_video_worker(duration, target_object, remote_fd, sender))
        .map_err(|error| format!("could not start PipeWire video worker: {error}"))?;
    let attempts = u32::from(super::super::linux_model::MAX_PIPEWIRE_VIDEO_RECOVERIES) + 1;
    let timeout = duration
        .saturating_mul(attempts)
        .saturating_add(VIDEO_STREAM_START_TIMEOUT.saturating_mul(attempts))
        .saturating_add(Duration::from_secs(2));
    receiver.recv_timeout(timeout).map_err(|error| {
        format!("PipeWire video worker did not return a capture result: {error}")
    })?
}

fn capture_pipewire_video_worker(
    duration: Duration,
    target_object: String,
    remote_fd: Option<OwnedFd>,
    result_sender: mpsc::SyncSender<Result<LinuxPipeWireVideoCaptureResult, String>>,
) {
    let camera_portal_remote = remote_fd.is_some();
    let recovery_permitted =
        pipewire_video_recovery_permitted(&target_object, camera_portal_remote);
    let mut remote_fd = remote_fd;
    let result = run_pipewire_video_session_with_recovery(recovery_permitted, |attempts| {
        capture_pipewire_video_session(
            duration,
            &target_object,
            remote_fd.take(),
            result_sender.clone(),
            attempts,
        )
    });
    if let Err(failure) = result {
        let _ = result_sender.send(Err(failure.to_string()));
    }
}

fn pipewire_video_recovery_permitted(target_object: &str, camera_portal_remote: bool) -> bool {
    !camera_portal_remote && target_object.parse::<u32>().is_err()
}

fn run_pipewire_video_session_with_recovery<T>(
    recovery_permitted: bool,
    mut capture: impl FnMut(u8) -> Result<T, PipeWireVideoSessionFailure>,
) -> Result<(T, u8), PipeWireVideoSessionFailure> {
    let mut recovery_attempts = 0_u8;
    loop {
        match capture(recovery_attempts) {
            Ok(result) => return Ok((result, recovery_attempts)),
            Err(failure) => match choose_pipewire_video_recovery(
                failure.kind(),
                recovery_attempts,
                recovery_permitted,
            ) {
                PipeWireVideoRecoveryAction::RecreateStream => {
                    recovery_attempts = recovery_attempts.saturating_add(1);
                    thread::sleep(Duration::from_millis(100));
                }
                PipeWireVideoRecoveryAction::Stop => return Err(failure),
            },
        }
    }
}

fn capture_pipewire_video_session(
    duration: Duration,
    target_object: &str,
    remote_fd: Option<OwnedFd>,
    result_sender: mpsc::SyncSender<Result<LinuxPipeWireVideoCaptureResult, String>>,
    recovery_attempts: u8,
) -> Result<(), PipeWireVideoSessionFailure> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|error| format!("PipeWire main loop creation failed: {error}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|error| format!("PipeWire context creation failed: {error}"))?;
    let core = match remote_fd {
        Some(remote_fd) => context.connect_fd_rc(remote_fd, None),
        None => context.connect_rc(None),
    }
    .map_err(|error| format!("PipeWire server connection failed: {error}"))?;
    let (target_node_id, target_formats) =
        enumerate_target_video_formats(&core, &mainloop, target_object)?;
    let target_formats: Vec<_> = target_formats
        .into_iter()
        .filter(|format| supports_pipewire_video_format(format))
        .collect();
    if target_formats.is_empty() {
        return Err(format!(
            "PipeWire video source {target_object} exposes no supported uncompressed video formats"
        )
        .into());
    }
    let stats = Arc::new(CaptureStats::default());
    let frames = Arc::new(
        VideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY)
            .map_err(|error| format!("could not create video frame queue: {error}"))?,
    );
    let capture_started = Instant::now();
    let release_queue = Arc::new(ArrayQueue::new(VIDEO_BUFFER_COUNT * 2));
    let outstanding_buffers = Arc::new(AtomicUsize::new(0));
    let native_buffers = Arc::new(AtomicUsize::new(0));
    let stream = pw::stream::StreamRc::new(
        core,
        "SuperiorTeams Native Media Engine PipeWire camera capture",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Camera",
            *pw::keys::TARGET_OBJECT => target_object,
        },
    )
    .map_err(|error| format!("could not create PipeWire video stream: {error}"))?;

    let listener = stream
        .add_local_listener_with_user_data(StreamUserData {
            negotiated_format: Default::default(),
            stats: Arc::clone(&stats),
            frames: Arc::clone(&frames),
            release_queue: Arc::clone(&release_queue),
            outstanding_buffers: Arc::clone(&outstanding_buffers),
            native_buffers: Arc::clone(&native_buffers),
            capture_started,
        })
        .add_buffer(|_, user_data, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: PipeWire owns this pw_buffer until remove_buffer. Its
            // user_data is reserved here for the stable slot Arc.
            unsafe {
                let slot = Arc::new(LinuxPipeWireNativeVideoFrame::new(
                    buffer as usize,
                    Arc::clone(&user_data.release_queue),
                    Arc::clone(&user_data.stats),
                    Arc::clone(&user_data.outstanding_buffers),
                ));
                (*buffer).user_data = Arc::into_raw(slot) as *mut std::ffi::c_void;
                user_data.native_buffers.fetch_add(1, Ordering::Relaxed);
            }
        })
        .remove_buffer(|_, user_data, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: add_buffer installs exactly one persistent Arc pointer.
            unsafe {
                let raw = (*buffer).user_data as *const LinuxPipeWireNativeVideoFrame;
                if !raw.is_null() {
                    (*buffer).user_data = std::ptr::null_mut();
                    drop(Arc::from_raw(raw));
                    user_data.native_buffers.fetch_sub(1, Ordering::Relaxed);
                }
            }
        })
        .state_changed(|_, user_data, _, state| {
            let state_code = match state {
                pw::stream::StreamState::Unconnected => 0,
                pw::stream::StreamState::Connecting => 1,
                pw::stream::StreamState::Paused => 2,
                pw::stream::StreamState::Streaming => 3,
                pw::stream::StreamState::Error(_) => 4,
            };
            let previous_state = user_data
                .stats
                .stream_state
                .swap(state_code, Ordering::AcqRel);
            if previous_state == 3 && state_code != 3 {
                user_data
                    .stats
                    .stream_interrupted
                    .store(true, Ordering::Release);
            }
            if state_code == 4 {
                user_data.stats.stream_failed.store(true, Ordering::Release);
                if let pw::stream::StreamState::Error(reason) = state {
                    if let Ok(mut stream_error) = user_data.stats.stream_error.lock() {
                        *stream_error = Some(reason);
                    }
                }
            }
        })
        .param_changed(|stream, user_data, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Some(param) = param else {
                return;
            };
            let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param)
            else {
                return;
            };
            if media_type != spa::param::format::MediaType::Video
                || media_subtype != spa::param::format::MediaSubtype::Raw
                || user_data.negotiated_format.parse(param).is_err()
            {
                return;
            }
            let size = user_data.negotiated_format.size();
            user_data.stats.width.store(size.width, Ordering::Relaxed);
            user_data.stats.height.store(size.height, Ordering::Relaxed);
            user_data.stats.video_format_raw.store(
                user_data.negotiated_format.format().as_raw(),
                Ordering::Relaxed,
            );
            let buffers = match video_buffer_negotiation_params(Some((
                user_data.negotiated_format.format(),
                size.width,
                size.height,
            ))) {
                Ok(params) => params,
                Err(reason) => {
                    user_data.stats.stream_failed.store(true, Ordering::Release);
                    if let Ok(mut error) = user_data.stats.stream_error.lock() {
                        *error = Some(reason);
                    }
                    return;
                }
            };
            let mut pods = match buffers
                .iter()
                .map(|bytes| {
                    spa::pod::Pod::from_bytes(bytes).ok_or_else(|| {
                        "could not build PipeWire video buffer negotiation parameters".to_owned()
                    })
                })
                .collect::<Result<Vec<_>, _>>()
            {
                Ok(pods) => pods,
                Err(reason) => {
                    user_data.stats.stream_failed.store(true, Ordering::Release);
                    if let Ok(mut error) = user_data.stats.stream_error.lock() {
                        *error = Some(reason);
                    }
                    return;
                }
            };
            if let Err(error) = stream.update_params(&mut pods) {
                user_data.stats.stream_failed.store(true, Ordering::Release);
                if let Ok(mut stream_error) = user_data.stats.stream_error.lock() {
                    *stream_error = Some(format!(
                        "could not negotiate PipeWire video buffers: {error}"
                    ));
                }
            }
        })
        .process(|stream, user_data| {
            let Some(mut buffer) = DequeuedPipeWireVideoBuffer::dequeue(stream) else {
                return;
            };
            // SAFETY: the raw buffer is dequeued and owned by this callback.
            let raw = unsafe { &mut *buffer.raw() };
            let spa_buffer = unsafe { raw.buffer.as_ref() };
            let header = spa_buffer.and_then(|spa_buffer| unsafe {
                let metadata =
                    spa::sys::spa_buffer_find_meta(spa_buffer, spa::sys::SPA_META_Header);
                if metadata.is_null() || (*metadata).data.is_null() {
                    None
                } else {
                    Some(&*((*metadata).data as *const spa::sys::spa_meta_header))
                }
            });
            if header.is_some() {
                user_data
                    .stats
                    .timestamp_metadata_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if header
                .is_some_and(|header| header.flags & spa::sys::SPA_META_HEADER_FLAG_CORRUPTED != 0)
            {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let header_pts_ns = header.map(|header| header.pts);
            let callback_timestamp_ns = user_data
                .capture_started
                .elapsed()
                .as_nanos()
                .min(u128::from(u64::MAX)) as u64;
            let graph_time = sample_pipewire_graph_time(stream);
            let (timestamp_ns, timestamp_source) =
                resolve_pipewire_capture_timestamp(header_pts_ns, graph_time, callback_timestamp_ns);
            if timestamp_source == PipeWireTimestampSource::GraphClock {
                user_data
                    .stats
                    .timestamp_pipewire_clock_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if timestamp_source == PipeWireTimestampSource::HostMonotonicFallback {
                user_data
                    .stats
                    .timestamp_host_monotonic_fallback_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if matches!(
                timestamp_source,
                PipeWireTimestampSource::HostMonotonicFallback
                    | PipeWireTimestampSource::LocalFallback
            ) {
                user_data
                    .stats
                    .timestamp_fallbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            let size = user_data.negotiated_format.size();
            let mut payload_bytes = 0_u64;
            let plane_count = spa_buffer.map_or(0, |spa_buffer| spa_buffer.n_datas as usize);
            let mut planes = [NativePlaneView::default(); 2];
            let mut layouts = Vec::with_capacity(2);
            let mut mapping_failed = false;
            if spa_buffer.is_none() {
                mapping_failed = true;
                record_first_video_frame_failure(
                    &user_data.stats,
                    LinuxPipeWireVideoFrameFailureStage::MissingBuffer,
                );
            } else if plane_count == 0 || plane_count > 2 {
                mapping_failed = true;
                record_first_video_frame_failure(
                    &user_data.stats,
                    LinuxPipeWireVideoFrameFailureStage::InvalidPlaneCount,
                );
            }
            let mut has_payload = false;
            for (index, plane) in planes.iter_mut().enumerate().take(plane_count.min(2)) {
                let data = unsafe { &mut *spa_buffer.unwrap().datas.add(index) };
                let data_type = spa::buffer::DataType::from_raw(data.type_);
                let dma_buf_fd = (data_type == spa::buffer::DataType::DmaBuf)
                    .then(|| i32::try_from(data.fd).ok())
                    .flatten();
                match classify_pipewire_memory_type(data_type) {
                    PipeWireMemoryType::Invalid => {
                        user_data
                            .stats
                            .invalid_buffers
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    PipeWireMemoryType::MemPtr => {
                        user_data
                            .stats
                            .mem_ptr_buffers
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    PipeWireMemoryType::MemFd => {
                        user_data
                            .stats
                            .mem_fd_buffers
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    PipeWireMemoryType::DmaBuf => {
                        user_data
                            .stats
                            .dma_buf_buffers
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    PipeWireMemoryType::MemId => {
                        user_data
                            .stats
                            .mem_id_buffers
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    PipeWireMemoryType::Unknown(raw) => {
                        user_data
                            .stats
                            .unknown_buffers
                            .fetch_add(1, Ordering::Relaxed);
                        let _ = user_data.stats.first_unknown_type.compare_exchange(
                            0,
                            raw,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        );
                    }
                }
                let Some(chunk) = (unsafe { data.chunk.as_ref() }) else {
                    mapping_failed = true;
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::MissingChunk,
                    );
                    continue;
                };
                let (chunk_offset, chunk_size, row_stride) =
                    (chunk.offset, chunk.size, chunk.stride);
                payload_bytes = payload_bytes.saturating_add(u64::from(chunk_size));
                if chunk.flags as u32 & spa::sys::SPA_CHUNK_FLAG_CORRUPTED != 0 {
                    user_data
                        .stats
                        .malformed_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    mapping_failed = true;
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::CorruptedChunk,
                    );
                    continue;
                }
                if chunk_size == 0 {
                    if plane_count > 1 {
                        mapping_failed = true;
                    }
                    continue;
                }
                has_payload = true;
                if !matches!(
                    data_type,
                    spa::buffer::DataType::MemPtr
                        | spa::buffer::DataType::MemFd
                        | spa::buffer::DataType::DmaBuf
                ) {
                    mapping_failed = true;
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::UnsupportedMemoryType,
                    );
                    continue;
                }
                if data_type == spa::buffer::DataType::DmaBuf && dma_buf_fd.is_none() {
                    mapping_failed = true;
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::InvalidDmaBufDescriptor,
                    );
                    continue;
                }
                if (data.data.is_null() && data_type != spa::buffer::DataType::DmaBuf)
                    || row_stride <= 0
                {
                    mapping_failed = true;
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::InvalidPlaneData,
                    );
                    continue;
                }
                let offset = usize::try_from(chunk_offset).unwrap_or(usize::MAX);
                let len = usize::try_from(chunk_size).unwrap_or(usize::MAX);
                let end = offset.checked_add(len);
                if end.is_none_or(|end| end > data.maxsize as usize) {
                    mapping_failed = true;
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::PlaneOutsideBuffer,
                    );
                    continue;
                }
                let start_ptr = if data.data.is_null() {
                    std::ptr::null()
                } else {
                    unsafe { (data.data as *const u8).add(offset) }
                };
                let stride = row_stride as usize;
                *plane = NativePlaneView {
                    data: start_ptr as usize,
                    length: len,
                    row_stride: stride,
                    rows: 0,
                    dma_buf: (data_type == spa::buffer::DataType::DmaBuf)
                        .then_some(dma_buf_fd)
                        .flatten()
                        .map(|fd| NativeDmaBufPlaneDescriptor {
                            fd,
                            offset: (data.mapoffset as usize).saturating_add(chunk_offset as usize),
                            row_stride: stride,
                            size: len,
                            modifier: user_data.negotiated_format.modifier(),
                        }),
                };
                layouts.push(VideoPlaneLayout {
                    offset: None,
                    row_stride: stride,
                    rows: 0,
                });
            }
            if !has_payload {
                user_data
                    .stats
                    .empty_buffer_callbacks
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            if mapping_failed {
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
            } else if plane_count > 0 {
                let sequence = user_data.stats.sequence.fetch_add(1, Ordering::Relaxed);
                let Some((pixel_format, bit_depth, rows_per_plane)) = pipewire_video_layout(
                    user_data.negotiated_format.format(),
                    size.width,
                    size.height,
                    plane_count,
                ) else {
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::UnsupportedVideoFormat,
                    );
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let combined = plane_count == 1
                    && matches!(pixel_format, PixelFormat::Nv12 | PixelFormat::P010);
                if combined {
                    let chroma_rows = rows_per_plane[1];
                    let y_len = planes[0].row_stride.saturating_mul(size.height as usize);
                    let uv_len = planes[0].row_stride.saturating_mul(chroma_rows);
                    if y_len.saturating_add(uv_len) > planes[0].length {
                        record_first_video_frame_failure(
                            &user_data.stats,
                            LinuxPipeWireVideoFrameFailureStage::TruncatedCombinedFrame,
                        );
                        user_data
                            .stats
                            .frame_copy_failures
                            .fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                    let base = planes[0].data;
                    let dma_buf_plane_0 = planes[0].dma_buf.map(|mut descriptor| {
                        descriptor.size = y_len;
                        descriptor
                    });
                    let dma_buf_plane_1 = planes[0].dma_buf.map(|mut descriptor| {
                        descriptor.offset = descriptor.offset.saturating_add(y_len);
                        descriptor.size = uv_len;
                        descriptor
                    });
                    planes[1] = NativePlaneView {
                        data: if base != 0 { base + y_len } else { 0 },
                        length: uv_len,
                        row_stride: planes[0].row_stride,
                        rows: chroma_rows,
                        dma_buf: dma_buf_plane_1,
                    };
                    planes[0].length = y_len;
                    planes[0].dma_buf = dma_buf_plane_0;
                    layouts[0].rows = size.height as usize;
                    layouts.push(VideoPlaneLayout {
                        offset: None,
                        row_stride: planes[1].row_stride,
                        rows: chroma_rows,
                    });
                } else {
                    for index in 0..plane_count {
                        let rows = rows_per_plane[index];
                        let required = planes[index].row_stride.saturating_mul(rows);
                        if required > planes[index].length {
                            mapping_failed = true;
                            record_first_video_frame_failure(
                                &user_data.stats,
                                LinuxPipeWireVideoFrameFailureStage::TruncatedPlane,
                            );
                            break;
                        }
                        planes[index].length = required;
                        planes[index].rows = rows;
                        layouts[index].rows = rows;
                    }
                }
                if mapping_failed {
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::InvalidVideoFrameFormat,
                    );
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let format = VideoFormat {
                    pixel_format,
                    width: size.width,
                    height: size.height,
                    planes: layouts,
                    colorimetry: Colorimetry::default(),
                    bit_depth,
                };
                if format.validate(None).is_err() {
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::InvalidVideoFrameFormat,
                    );
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let slot_ptr = raw.user_data as *const LinuxPipeWireNativeVideoFrame;
                if slot_ptr.is_null() {
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::MissingNativeBufferSlot,
                    );
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                // SAFETY: add_buffer installed a persistent Arc until remove_buffer.
                unsafe { Arc::increment_strong_count(slot_ptr) };
                let slot = unsafe { Arc::from_raw(slot_ptr) };
                if slot.leases.load(Ordering::Acquire) != 0 {
                    // This pw_buffer is still backing a live VideoFrame. Keep
                    // it out of PipeWire's pool even on the malformed duplicate
                    // callback path so the producer cannot overwrite leased data.
                    buffer.retain();
                    record_first_video_frame_failure(
                        &user_data.stats,
                        LinuxPipeWireVideoFrameFailureStage::BufferSlotStillLeased,
                    );
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                unsafe {
                    slot.update(NativeFrameView {
                        planes,
                        plane_count: if combined { 2 } else { plane_count },
                    })
                };
                let resource: Arc<dyn NativeFrameResource> = slot;
                match VideoFrame::from_native(
                    VideoFrameMetadata {
                        sequence,
                        timestamp_ns,
                        clock_domain: match timestamp_source {
                            PipeWireTimestampSource::GraphClock
                            | PipeWireTimestampSource::HostMonotonicFallback => {
                                superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic
                            }
                            PipeWireTimestampSource::BufferMetadata => {
                                let node_id = stream.node_id();
                                if node_id == u32::MAX {
                                    superiorteams_media_core::clock::TimestampClockDomain::Unknown
                                } else {
                                    superiorteams_media_core::clock::TimestampClockDomain::StreamPresentation(
                                        u64::from(node_id),
                                    )
                                }
                            }
                            PipeWireTimestampSource::LocalFallback => {
                                superiorteams_media_core::clock::TimestampClockDomain::Unknown
                            }
                        },
                        format,
                    },
                    resource,
                ) {
                    Ok(frame) => {
                        buffer.retain();
                        let _ = user_data.frames.push_latest(frame);
                        if planes
                            .iter()
                            .take(if combined { 2 } else { plane_count })
                            .all(|plane| plane.data != 0)
                        {
                            user_data
                                .stats
                                .cpu_mapped_frames
                                .fetch_add(1, Ordering::Relaxed);
                            user_data
                                .stats
                                .cpu_mapped_bytes
                                .fetch_add(payload_bytes, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        record_first_video_frame_failure(
                            &user_data.stats,
                            LinuxPipeWireVideoFrameFailureStage::VideoFrameCreation,
                        );
                        user_data
                            .stats
                            .frame_copy_failures
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if payload_bytes > 0 {
                user_data
                    .stats
                    .payload_bytes_received
                    .fetch_add(payload_bytes, Ordering::Relaxed);
                user_data
                    .stats
                    .frames_received
                    .fetch_add(1, Ordering::Relaxed);
            }
        })
        .register()
        .map_err(|error| format!("could not register PipeWire video callbacks: {error}"))?;

    let mut params = target_formats
        .iter()
        .map(|format| {
            spa::pod::Pod::from_bytes(format)
                .ok_or_else(|| "PipeWire returned a malformed video format capability".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    if params.is_empty() {
        return Err("PipeWire source exposed no video format capabilities".into());
    }
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(target_node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|error| format!("could not connect to PipeWire video source: {error}"))?;

    let startup_deadline = Instant::now() + VIDEO_STREAM_START_TIMEOUT;
    while stats.stream_state.load(Ordering::Acquire) != 3
        && !stats.stream_failed.load(Ordering::Acquire)
        && Instant::now() < startup_deadline
    {
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)))
            < 0
        {
            stats.stream_failed.store(true, Ordering::Release);
        }
    }
    if stats.stream_state.load(Ordering::Acquire) != 3 {
        drop(listener);
        drop(stream);
        return Err(PipeWireVideoSessionFailure::FailedBeforeFirstFrame(
            if stats.stream_failed.load(Ordering::Acquire) {
                let reason = stats
                    .stream_error
                    .lock()
                    .ok()
                    .and_then(|error| error.clone())
                    .filter(|reason| !reason.is_empty());
                reason.map_or_else(
                    || "PipeWire video stream failed before becoming active".into(),
                    |reason| {
                        format!("PipeWire video stream failed before becoming active: {reason}")
                    },
                )
            } else {
                "PipeWire video stream did not become active within 5 seconds".into()
            },
        ));
    }
    let stream_node_id = stream.node_id();
    if stream_node_id == u32::MAX {
        drop(listener);
        drop(stream);
        return Err("PipeWire video stream became active without a node id".into());
    }
    stats
        .stream_node_id
        .store(stream_node_id, Ordering::Relaxed);

    let capture_deadline = Instant::now() + duration;
    while Instant::now() < capture_deadline {
        let wait = (capture_deadline - Instant::now()).min(Duration::from_millis(20));
        if mainloop.loop_().iterate(pw::loop_::Timeout::Finite(wait)) < 0 {
            drop(listener);
            drop(stream);
            let reason = "PipeWire main loop failed during video capture".into();
            let failure = if stats.frames_received.load(Ordering::Acquire) > 0 {
                PipeWireVideoSessionFailure::StreamInterrupted(reason)
            } else {
                PipeWireVideoSessionFailure::FailedBeforeFirstFrame(reason)
            };
            return Err(failure);
        }
        requeue_released_video_buffers(&stream, &release_queue, &outstanding_buffers, &stats);
        if stats.stream_interrupted.load(Ordering::Acquire)
            || stats.stream_failed.load(Ordering::Acquire)
        {
            drop(listener);
            drop(stream);
            let reason = stats
                .stream_error
                .lock()
                .ok()
                .and_then(|error| error.clone())
                .filter(|reason| !reason.is_empty())
                .map_or_else(
                    || "PipeWire video stream was interrupted".into(),
                    |reason| format!("PipeWire video stream entered an error state: {reason}"),
                );
            let failure = if stats.frames_received.load(Ordering::Acquire) > 0 {
                PipeWireVideoSessionFailure::StreamInterrupted(reason)
            } else {
                PipeWireVideoSessionFailure::FailedBeforeFirstFrame(reason)
            };
            return Err(failure);
        }
    }

    let _ = stream.set_active(false);
    let queue = frames.metrics();
    let unknown = stats.unknown_buffers.load(Ordering::Relaxed);
    let metrics = LinuxPipeWireVideoCaptureMetrics {
        stream_node_id,
        recovery_attempts: u64::from(recovery_attempts),
        frames_received: stats.frames_received.load(Ordering::Relaxed),
        payload_bytes_received: stats.payload_bytes_received.load(Ordering::Relaxed),
        cpu_copy_bytes: stats.cpu_copy_bytes.load(Ordering::Relaxed),
        cpu_frames_copied: stats.cpu_frames_copied.load(Ordering::Relaxed),
        cpu_mapped_frames: stats.cpu_mapped_frames.load(Ordering::Relaxed),
        cpu_mapped_bytes: stats.cpu_mapped_bytes.load(Ordering::Relaxed),
        native_buffers_held: stats.native_buffers_held.load(Ordering::Relaxed),
        native_buffers_released: stats.native_buffers_released.load(Ordering::Relaxed),
        release_queue_overflows: stats.release_queue_overflows.load(Ordering::Relaxed),
        empty_buffer_callbacks: stats.empty_buffer_callbacks.load(Ordering::Relaxed),
        frame_copy_failures: stats.frame_copy_failures.load(Ordering::Relaxed),
        first_frame_copy_failure: video_frame_failure_stage_from_code(
            stats.first_frame_copy_failure.load(Ordering::Relaxed),
        ),
        malformed_buffers: stats.malformed_buffers.load(Ordering::Relaxed),
        queue_dropped_oldest: queue.dropped_oldest,
        timestamp_metadata_buffers: stats.timestamp_metadata_buffers.load(Ordering::Relaxed),
        timestamp_pipewire_clock_buffers: stats
            .timestamp_pipewire_clock_buffers
            .load(Ordering::Relaxed),
        timestamp_host_monotonic_fallback_buffers: stats
            .timestamp_host_monotonic_fallback_buffers
            .load(Ordering::Relaxed),
        timestamp_fallbacks: stats.timestamp_fallbacks.load(Ordering::Relaxed),
        width: stats.width.load(Ordering::Relaxed),
        height: stats.height.load(Ordering::Relaxed),
        video_format_raw: stats.video_format_raw.load(Ordering::Relaxed),
        buffer_data: PipeWireBufferDataCounts {
            invalid: stats.invalid_buffers.load(Ordering::Relaxed),
            mem_ptr: stats.mem_ptr_buffers.load(Ordering::Relaxed),
            mem_fd: stats.mem_fd_buffers.load(Ordering::Relaxed),
            dma_buf: stats.dma_buf_buffers.load(Ordering::Relaxed),
            mem_id: stats.mem_id_buffers.load(Ordering::Relaxed),
            unknown,
            first_unknown_raw_type: (unknown > 0)
                .then(|| stats.first_unknown_type.load(Ordering::Relaxed)),
        },
    };
    if metrics.frames_received == 0 {
        drop(listener);
        drop(stream);
        return Err(PipeWireVideoSessionFailure::NoFrames(
            "PipeWire video stream was active but delivered no frames".into(),
        ));
    }
    let mut captured_frames = Vec::with_capacity(queue.queued);
    while let Some(frame) = frames.try_pop() {
        captured_frames.push(frame);
    }
    let result = LinuxPipeWireVideoCaptureResult {
        metrics,
        frames: captured_frames,
    };
    if let Err(error) = result_sender.send(Ok(result)) {
        drop(error.0);
    }
    while outstanding_buffers.load(Ordering::Acquire) > 0 {
        requeue_released_video_buffers(&stream, &release_queue, &outstanding_buffers, &stats);
        let _ = mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(10)));
    }
    drop(listener);
    drop(stream);
    Ok(())
}

fn requeue_released_video_buffers(
    stream: &pw::stream::Stream,
    release_queue: &ArrayQueue<usize>,
    outstanding_buffers: &AtomicUsize,
    stats: &CaptureStats,
) {
    while let Some(buffer_id) = release_queue.pop() {
        // SAFETY: all queued IDs came from this still-live stream and the
        // matching pw_buffer lease reached zero before entering the queue.
        unsafe { stream.queue_raw_buffer(buffer_id as *mut pw::sys::pw_buffer) };
        outstanding_buffers.fetch_sub(1, Ordering::AcqRel);
        stats
            .native_buffers_released
            .fetch_add(1, Ordering::Relaxed);
    }
}

fn enumerate_target_video_formats(
    core: &pw::core::CoreRc,
    mainloop: &pw::main_loop::MainLoopRc,
    target_object: &str,
) -> Result<(u32, Vec<Vec<u8>>), String> {
    let registry = core
        .get_registry_rc()
        .map_err(|error| format!("could not access PipeWire registry: {error}"))?;
    let formats = Rc::new(RefCell::new(Vec::new()));
    let nodes_and_listeners = Rc::new(RefCell::new(Vec::new()));
    let target_found = Rc::new(AtomicBool::new(false));
    let matched_node_id = Arc::new(AtomicU32::new(u32::MAX));
    let target_numeric = target_object.parse::<u32>().ok();
    let target_name = target_object.to_owned();
    let event_formats = Rc::clone(&formats);
    let event_nodes = Rc::clone(&nodes_and_listeners);
    let event_found = Rc::clone(&target_found);
    let event_node_id = Arc::clone(&matched_node_id);
    let event_registry = registry.clone();
    let listener = registry
        .add_listener_local()
        .global(move |global| {
            if global.type_ != pw::types::ObjectType::Node {
                return;
            }
            let props = global.props.as_ref();
            let matches_name = props
                .and_then(|props| props.get("node.name"))
                .is_some_and(|name| name == target_name);
            let matches_serial = props
                .and_then(|props| props.get("object.serial"))
                .is_some_and(|serial| serial.parse::<u32>().ok() == target_numeric);
            if !matches_name && !matches_serial && Some(global.id) != target_numeric {
                return;
            }

            event_found.store(true, Ordering::Release);
            event_node_id.store(global.id, Ordering::Release);
            let Ok(node) = event_registry.bind::<pw::node::Node, _>(global) else {
                return;
            };
            let node_formats = Rc::clone(&event_formats);
            let node_listener = node
                .add_listener_local()
                .param(move |_, id, _, _, param| {
                    if id != spa::param::ParamType::EnumFormat {
                        return;
                    }
                    if let Some(param) = param {
                        if let Ok(mut formats) = node_formats.try_borrow_mut() {
                            if formats.len() < 128 {
                                formats.push(param.as_bytes().to_vec());
                            }
                        }
                    }
                })
                .register();
            node.enum_params(0, Some(spa::param::ParamType::EnumFormat), 0, 128);
            if let Ok(mut nodes) = event_nodes.try_borrow_mut() {
                nodes.push((node, node_listener));
            }
        })
        .register();

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut formats_settled_at = None;
    while Instant::now() < deadline {
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)))
            < 0
        {
            return Err("PipeWire main loop failed while enumerating camera formats".into());
        }
        if target_found.load(Ordering::Acquire)
            && formats
                .try_borrow()
                .is_ok_and(|formats| !formats.is_empty())
        {
            let settle_deadline = formats_settled_at
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(80));
            if Instant::now() >= *settle_deadline {
                break;
            }
        }
    }
    drop(listener);
    drop(nodes_and_listeners);
    let formats = formats
        .try_borrow()
        .map_err(|_| "PipeWire video format enumeration remained busy".to_owned())?
        .clone();
    if formats.is_empty() {
        return Err(if target_found.load(Ordering::Acquire) {
            format!("PipeWire node {target_object} exposed no EnumFormat capabilities")
        } else {
            format!("PipeWire video source {target_object} was not found in the registry")
        });
    }
    let node_id = matched_node_id.load(Ordering::Acquire);
    if node_id == u32::MAX {
        return Err(format!(
            "PipeWire video source {target_object} could not be bound"
        ));
    }
    Ok((node_id, formats))
}

pub(crate) fn pipewire_video_layout(
    source_format: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
    data_count: usize,
) -> Option<(PixelFormat, u8, [usize; 2])> {
    use spa::param::video::VideoFormat as Format;

    if width == 0 || height == 0 {
        return None;
    }
    let height = usize::try_from(height).ok()?;
    let chroma_rows = height / 2 + height % 2;
    let (pixel_format, bit_depth, plane_count) = match source_format {
        Format::BGRA => (PixelFormat::Bgra8, 8, 1),
        Format::RGBA => (PixelFormat::Rgba8, 8, 1),
        Format::YUY2 => (PixelFormat::Yuyv, 8, 1),
        Format::NV12 => (PixelFormat::Nv12, 8, 2),
        Format::P010_10LE => (PixelFormat::P010, 10, 2),
        _ => return None,
    };
    let valid_data_count = if plane_count == 1 {
        data_count == 1
    } else {
        data_count == 1 || data_count == 2
    };
    if !valid_data_count {
        return None;
    }
    Some((pixel_format, bit_depth, [height, chroma_rows]))
}

pub(crate) fn supports_pipewire_video_format(bytes: &[u8]) -> bool {
    let Some(param) = spa::pod::Pod::from_bytes(bytes) else {
        return false;
    };
    if spa::param::format_utils::parse_format(param).ok()
        != Some((
            spa::param::format::MediaType::Video,
            spa::param::format::MediaSubtype::Raw,
        ))
    {
        return false;
    }
    let mut format = spa::param::video::VideoInfoRaw::new();
    format.parse(param).is_ok() && pipewire_video_layout(format.format(), 2, 2, 1).is_some()
}

fn pipewire_video_buffer_layout(
    format: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
) -> Option<(i32, i32)> {
    use spa::param::video::VideoFormat as Format;

    let width = usize::try_from(width).ok()?;
    let height = usize::try_from(height).ok()?;
    let (bytes_per_pixel, planar) = match format {
        Format::BGRA | Format::RGBA => (4_usize, false),
        Format::YUY2 => (2, false),
        Format::NV12 => (1, true),
        Format::P010_10LE => (2, true),
        _ => return None,
    };
    let stride = width.checked_mul(bytes_per_pixel)?;
    let luma_size = stride.checked_mul(height)?;
    let frame_size = if planar {
        luma_size.checked_add(stride.checked_mul(height.div_ceil(2))?)?
    } else {
        luma_size
    };
    Some((i32::try_from(frame_size).ok()?, i32::try_from(stride).ok()?))
}

pub(crate) fn video_buffer_negotiation_params(
    video_format: Option<(spa::param::video::VideoFormat, u32, u32)>,
) -> Result<Vec<Vec<u8>>, String> {
    let buffer_types = (1_i32 << spa::buffer::DataType::MemFd.as_raw())
        | (1_i32 << spa::buffer::DataType::MemPtr.as_raw())
        | (1_i32 << spa::buffer::DataType::DmaBuf.as_raw());
    let (size, stride) = video_format
        .and_then(|(format, width, height)| pipewire_video_buffer_layout(format, width, height))
        .unwrap_or((1, 0));
    let buffer_param = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamBuffers.as_raw(),
        id: spa::param::ParamType::Buffers.as_raw(),
        properties: vec![
            spa::pod::Property::new(spa::sys::SPA_PARAM_BUFFERS_buffers, spa_int_range(4, 2, 8)),
            spa::pod::Property::new(spa::sys::SPA_PARAM_BUFFERS_blocks, spa_int_range(1, 1, 2)),
            spa::pod::Property::new(
                spa::sys::SPA_PARAM_BUFFERS_size,
                spa_int_range(size, size, i32::MAX),
            ),
            spa::pod::Property::new(
                spa::sys::SPA_PARAM_BUFFERS_stride,
                spa_int_range(stride, stride, i32::MAX),
            ),
            spa::pod::Property::new(
                spa::sys::SPA_PARAM_BUFFERS_dataType,
                spa_int_flags(buffer_types),
            ),
        ],
    };
    let mut params = vec![serialize_video_param(buffer_param)?];
    params.push(serialize_video_meta_param(
        spa::sys::SPA_META_Header,
        std::mem::size_of::<spa::sys::spa_meta_header>(),
    )?);
    params.push(serialize_video_meta_param(
        spa::sys::SPA_META_VideoCrop,
        std::mem::size_of::<spa::sys::spa_meta_region>(),
    )?);
    params.push(serialize_video_meta_param(
        spa::sys::SPA_META_VideoTransform,
        std::mem::size_of::<spa::sys::spa_meta_videotransform>(),
    )?);
    Ok(params)
}

fn serialize_video_meta_param(meta_type: u32, size: usize) -> Result<Vec<u8>, String> {
    let size = i32::try_from(size)
        .map_err(|_| "PipeWire video metadata size is out of range".to_owned())?;
    let param = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamMeta.as_raw(),
        id: spa::param::ParamType::Meta.as_raw(),
        properties: vec![
            spa::pod::Property::new(
                spa::sys::SPA_PARAM_META_type,
                spa::pod::Value::Id(spa::utils::Id(meta_type)),
            ),
            spa::pod::Property::new(spa::sys::SPA_PARAM_META_size, spa::pod::Value::Int(size)),
        ],
    };
    serialize_video_param(param)
}

fn spa_int_range(default: i32, min: i32, max: i32) -> spa::pod::Value {
    spa::pod::Value::Choice(spa::pod::ChoiceValue::Int(spa::utils::Choice(
        spa::utils::ChoiceFlags::empty(),
        spa::utils::ChoiceEnum::Range { default, min, max },
    )))
}

fn spa_int_flags(flags: i32) -> spa::pod::Value {
    spa::pod::Value::Choice(spa::pod::ChoiceValue::Int(spa::utils::Choice(
        spa::utils::ChoiceFlags::empty(),
        spa::utils::ChoiceEnum::Flags {
            default: flags,
            flags: vec![flags],
        },
    )))
}

fn serialize_video_param(param: spa::pod::Object) -> Result<Vec<u8>, String> {
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(param),
    )
    .map(|serialized| serialized.0.into_inner())
    .map_err(|error| format!("could not serialize PipeWire video parameters: {error}"))
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn recovery_requires_a_stable_named_target_and_unrestricted_connection() {
        assert!(pipewire_video_recovery_permitted(
            "v4l2_input.pci-0000_00_14.0-usb-0_6_1.0",
            false
        ));
        assert!(!pipewire_video_recovery_permitted("84", false));
        assert!(!pipewire_video_recovery_permitted(
            "v4l2_input.pci-0000_00_14.0-usb-0_6_1.0",
            true
        ));
    }

    #[test]
    fn interrupted_explicit_video_source_is_recreated_once() {
        let mut attempts = Vec::new();
        let (session_result, recoveries) =
            run_pipewire_video_session_with_recovery(true, |attempt| {
                attempts.push(attempt);
                if attempt == 0 {
                    Err(PipeWireVideoSessionFailure::StreamInterrupted(
                        "simulated source disconnect".into(),
                    ))
                } else {
                    Ok("frames resumed")
                }
            })
            .expect("the second stream attempt should recover");

        assert_eq!(session_result, "frames resumed");
        assert_eq!(recoveries, 1);
        assert_eq!(attempts, [0, 1]);
    }

    #[test]
    fn retry_is_disabled_when_permission_or_source_identity_cannot_be_reused() {
        let mut attempts = 0;
        let result = run_pipewire_video_session_with_recovery(false, |_| {
            attempts += 1;
            Err::<(), _>(PipeWireVideoSessionFailure::StreamInterrupted(
                "remote or source identity cannot be reused".into(),
            ))
        });

        assert!(matches!(
            result,
            Err(PipeWireVideoSessionFailure::StreamInterrupted(_))
        ));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn startup_failure_and_second_interruption_stop_without_unbounded_retry() {
        let mut startup_attempts = 0;
        let startup = run_pipewire_video_session_with_recovery(false, |_| {
            startup_attempts += 1;
            Err::<(), _>(PipeWireVideoSessionFailure::FailedBeforeFirstFrame(
                "source did not start".into(),
            ))
        });
        assert!(startup.is_err());
        assert_eq!(startup_attempts, 1);

        let mut interruption_attempts = 0;
        let interrupted = run_pipewire_video_session_with_recovery(true, |_| {
            interruption_attempts += 1;
            Err::<(), _>(PipeWireVideoSessionFailure::StreamInterrupted(
                "source still unavailable".into(),
            ))
        });
        assert!(interrupted.is_err());
        assert_eq!(interruption_attempts, 2);
    }
}
