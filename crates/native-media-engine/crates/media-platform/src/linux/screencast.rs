use ashpd::WindowIdentifier;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{
    any::Any,
    cell::UnsafeCell,
    collections::HashMap,
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crossbeam_queue::ArrayQueue;
use futures_util::StreamExt;

use crate::linux_model::{
    PipeWireFailureKind, PipeWireRecoveryAction, PipeWireStreamLifecycle, PipeWireStreamState,
    PortalCaptureFailureStage, choose_pipewire_recovery,
};
use ashpd::desktop::{
    PersistMode, Session,
    screencast::{
        CursorMode, Screencast, SelectSourcesOptions, SourceType, Stream as ScreenCastStream,
    },
};
use pipewire as pw;
use pw::{properties::properties, spa};
use superiorteams_media_core::frame::{
    Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
    VideoFrameError, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_core::video_queue::VideoFrameQueue;

const SCREEN_FRAME_QUEUE_CAPACITY: usize = 4;
const PORTAL_CONTROL_TIMEOUT: Duration = Duration::from_secs(10);
const PORTAL_PICKER_TIMEOUT: Duration = Duration::from_secs(120);
const PORTAL_STREAM_CONTROL_TIMEOUT: Duration = Duration::from_secs(3);
const PORTAL_STREAM_CONTROL_RESPONSE_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireVideoFrameError {
    UnsupportedFormat(u32),
    InvalidPlaneCount { expected: usize, actual: usize },
    EmptyDimensions,
    InvalidStride(i32),
    ChunkOutOfBounds,
    InvalidFrame(VideoFrameError),
}

/// Copy one mapped, packed raw PipeWire video chunk into an owned core frame.
/// DMA-BUF and planar formats deliberately require a different import/copy path.
#[allow(clippy::too_many_arguments)] // These are the independent fields of one SPA chunk and its frame metadata.
pub fn copy_pipewire_packed_video_frame(
    sequence: u64,
    timestamp_ns: u64,
    source_format: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
    source: &[u8],
    chunk_offset: u32,
    chunk_size: u32,
    row_stride: i32,
) -> Result<VideoFrame, PipeWireVideoFrameError> {
    let pixel_format = match source_format {
        spa::param::video::VideoFormat::BGRA => PixelFormat::Bgra8,
        spa::param::video::VideoFormat::RGBA => PixelFormat::Rgba8,
        spa::param::video::VideoFormat::YUY2 => PixelFormat::Yuyv,
        _ => {
            return Err(PipeWireVideoFrameError::UnsupportedFormat(
                source_format.as_raw(),
            ));
        }
    };
    if width == 0 || height == 0 {
        return Err(PipeWireVideoFrameError::EmptyDimensions);
    }
    let row_stride = usize::try_from(row_stride)
        .ok()
        .filter(|stride| *stride > 0)
        .ok_or(PipeWireVideoFrameError::InvalidStride(row_stride))?;
    let start =
        usize::try_from(chunk_offset).map_err(|_| PipeWireVideoFrameError::ChunkOutOfBounds)?;
    let size =
        usize::try_from(chunk_size).map_err(|_| PipeWireVideoFrameError::ChunkOutOfBounds)?;
    let end = start
        .checked_add(size)
        .ok_or(PipeWireVideoFrameError::ChunkOutOfBounds)?;
    let payload = source
        .get(start..end)
        .ok_or(PipeWireVideoFrameError::ChunkOutOfBounds)?;
    let opaque_padding_channel = matches!(
        source_format,
        spa::param::video::VideoFormat::BGRx | spa::param::video::VideoFormat::RGBx
    );
    let format = VideoFormat {
        pixel_format,
        width,
        height,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride,
            rows: usize::try_from(height).map_err(|_| PipeWireVideoFrameError::EmptyDimensions)?,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    format
        .validate(Some(payload.len()))
        .map_err(PipeWireVideoFrameError::InvalidFrame)?;
    let mut owned_bytes = payload.to_vec();
    if opaque_padding_channel {
        let visible_row_bytes = usize::try_from(width)
            .ok()
            .and_then(|width| width.checked_mul(4))
            .ok_or(PipeWireVideoFrameError::EmptyDimensions)?;
        for row in owned_bytes
            .chunks_exact_mut(row_stride)
            .take(height as usize)
        {
            for pixel in row[..visible_row_bytes].chunks_exact_mut(4) {
                pixel[3] = u8::MAX;
            }
        }
    }
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        },
        std::sync::Arc::from(owned_bytes),
    )
    .map_err(PipeWireVideoFrameError::InvalidFrame)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireMemoryType {
    Invalid,
    MemPtr,
    MemFd,
    DmaBuf,
    MemId,
    Unknown(u32),
}

pub fn classify_pipewire_memory_type(data_type: spa::buffer::DataType) -> PipeWireMemoryType {
    use spa::buffer::DataType;

    if data_type == DataType::Invalid {
        PipeWireMemoryType::Invalid
    } else if data_type == DataType::MemPtr {
        PipeWireMemoryType::MemPtr
    } else if data_type == DataType::MemFd {
        PipeWireMemoryType::MemFd
    } else if data_type == DataType::DmaBuf {
        PipeWireMemoryType::DmaBuf
    } else if data_type == DataType::MemId {
        PipeWireMemoryType::MemId
    } else {
        PipeWireMemoryType::Unknown(data_type.as_raw())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PipeWireBufferDataCounts {
    pub invalid: u64,
    pub mem_ptr: u64,
    pub mem_fd: u64,
    pub dma_buf: u64,
    pub mem_id: u64,
    pub unknown: u64,
    /// First SPA data type not recognized by this version of libspa.
    pub first_unknown_raw_type: Option<u32>,
}

/// Borrowed DMA-BUF metadata exposed only by Linux adapters. The fd remains
/// owned by the retained PipeWire buffer and is valid while its frame lease is
/// alive; consumers that import asynchronously must duplicate it first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct NativeDmaBufPlaneDescriptor {
    pub fd: i32,
    pub offset: usize,
    pub row_stride: usize,
    pub size: usize,
    pub modifier: u64,
}

/// A DMA-BUF plane descriptor borrowed from a live frame lease. The fd is
/// owned by PipeWire and must not outlive this borrow.
#[derive(Clone, Copy, Debug)]
pub struct LinuxDmaBufPlaneDescriptor<'a> {
    pub(crate) native: &'a NativeDmaBufPlaneDescriptor,
}

impl LinuxDmaBufPlaneDescriptor<'_> {
    pub fn fd(self) -> i32 {
        self.native.fd
    }

    pub fn offset(self) -> usize {
        self.native.offset
    }

    pub fn row_stride(self) -> usize {
        self.native.row_stride
    }

    pub fn size(self) -> usize {
        self.native.size
    }

    pub fn modifier(self) -> u64 {
        self.native.modifier
    }
}

impl PipeWireBufferDataCounts {
    pub fn record(&mut self, data_type: spa::buffer::DataType) {
        match classify_pipewire_memory_type(data_type) {
            PipeWireMemoryType::Invalid => self.invalid += 1,
            PipeWireMemoryType::MemPtr => self.mem_ptr += 1,
            PipeWireMemoryType::MemFd => self.mem_fd += 1,
            PipeWireMemoryType::DmaBuf => self.dma_buf += 1,
            PipeWireMemoryType::MemId => self.mem_id += 1,
            PipeWireMemoryType::Unknown(raw_type) => {
                self.unknown += 1;
                self.first_unknown_raw_type.get_or_insert(raw_type);
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxScreenCaptureMetrics {
    pub pipewire_node_id: u32,
    pub pipewire_serial: Option<u64>,
    /// Source category returned by the XDG Portal for the user's selection.
    pub selected_source_kind: Option<LinuxPortalSourceKind>,
    /// Opaque source identifier returned by the Portal, when provided.
    pub portal_stream_id: Option<String>,
    /// Portal mapping identifier; not a human-readable window title.
    pub portal_mapping_id: Option<String>,
    /// Source position in compositor coordinates, only when the Portal provides it.
    pub source_position: Option<(i32, i32)>,
    /// Source size in compositor coordinates, only when the Portal provides it.
    pub source_size: Option<(i32, i32)>,
    pub frames_received: u64,
    pub payload_bytes_received: u64,
    /// Bytes copied from mapped MemPtr/MemFd buffers into owned CPU frames.
    pub cpu_copy_bytes: u64,
    pub cpu_frames_copied: u64,
    /// CPU-mapped source payload delivered without a Vulkan image import; this does not imply a payload copy.
    pub cpu_mapped_frames: u64,
    pub cpu_mapped_bytes: u64,
    pub native_buffers_held: u64,
    pub native_buffers_released: u64,
    pub release_queue_overflows: u64,
    pub frame_copy_failures: u64,
    pub queue_dropped_oldest: u64,
    /// True while the managed PipeWire screen stream is intentionally paused.
    pub stream_paused: bool,
    pub width: u32,
    pub height: u32,
    pub video_format_raw: u32,
    /// Memory types actually attached to received buffers; this does not prove GPU import.
    pub buffer_data: PipeWireBufferDataCounts,
    /// Number of bounded Portal session recreations after a PipeWire interruption.
    pub recovery_attempts: u8,
    /// PipeWire header PTS buffers delivered by the Portal capture stream.
    pub timestamp_metadata_buffers: u64,
    /// Capture timestamps normalized using PipeWire graph time and stream delay.
    pub timestamp_pipewire_clock_buffers: u64,
    /// Frames timestamped using host monotonic time because the PipeWire graph clock was stale.
    pub timestamp_host_monotonic_fallback_buffers: u64,
    /// Frames whose timestamp could not use graph time and fell back to buffer PTS or local time.
    pub timestamp_fallbacks: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxPortalSourceKind {
    Monitor,
    Window,
    Virtual,
    Other,
}

fn portal_source_kind(source_type: Option<SourceType>) -> Option<LinuxPortalSourceKind> {
    source_type.map(|source_type| {
        if source_type == SourceType::MONITOR {
            LinuxPortalSourceKind::Monitor
        } else if source_type == SourceType::WINDOW {
            LinuxPortalSourceKind::Window
        } else if source_type == SourceType::VIRTUAL {
            LinuxPortalSourceKind::Virtual
        } else {
            LinuxPortalSourceKind::Other
        }
    })
}

fn capture_source(stream: &ScreenCastStream) -> LinuxScreenCaptureSource {
    LinuxScreenCaptureSource {
        pipewire_node_id: stream.pipe_wire_node_id(),
        pipewire_serial: stream.pipewire_serial(),
        selected_source_kind: portal_source_kind(stream.source_type()),
        portal_stream_id: stream.id().map(str::to_owned),
        portal_mapping_id: stream.mapping_id().map(str::to_owned),
        source_position: stream.position(),
        source_size: stream.size(),
    }
}

fn capture_metrics(
    source: &LinuxScreenCaptureSource,
    stats: &CaptureStats,
    frames: &VideoFrameQueue,
    recovery_attempts: u8,
) -> LinuxScreenCaptureMetrics {
    LinuxScreenCaptureMetrics {
        pipewire_node_id: source.pipewire_node_id,
        pipewire_serial: source.pipewire_serial,
        selected_source_kind: source.selected_source_kind,
        portal_stream_id: source.portal_stream_id.clone(),
        portal_mapping_id: source.portal_mapping_id.clone(),
        source_position: source.source_position,
        source_size: source.source_size,
        frames_received: stats.frames_received.load(Ordering::Relaxed),
        payload_bytes_received: stats.payload_bytes_received.load(Ordering::Relaxed),
        cpu_copy_bytes: stats.cpu_copy_bytes.load(Ordering::Relaxed),
        cpu_frames_copied: stats.cpu_frames_copied.load(Ordering::Relaxed),
        cpu_mapped_frames: stats.cpu_mapped_frames.load(Ordering::Relaxed),
        cpu_mapped_bytes: stats.cpu_mapped_bytes.load(Ordering::Relaxed),
        native_buffers_held: stats.native_buffers_held.load(Ordering::Relaxed),
        native_buffers_released: stats.native_buffers_released.load(Ordering::Relaxed),
        release_queue_overflows: stats.release_queue_overflows.load(Ordering::Relaxed),
        frame_copy_failures: stats.frame_copy_failures.load(Ordering::Relaxed),
        queue_dropped_oldest: frames.metrics().dropped_oldest,
        stream_paused: stats.stream_paused.load(Ordering::Acquire),
        width: stats.width.load(Ordering::Relaxed),
        height: stats.height.load(Ordering::Relaxed),
        video_format_raw: stats.video_format_raw.load(Ordering::Relaxed),
        buffer_data: stats.buffer_data.snapshot(),
        recovery_attempts,
        timestamp_metadata_buffers: stats.timestamp_metadata_buffers.load(Ordering::Relaxed),
        timestamp_pipewire_clock_buffers: stats
            .timestamp_pipewire_clock_buffers
            .load(Ordering::Relaxed),
        timestamp_host_monotonic_fallback_buffers: stats
            .timestamp_host_monotonic_fallback_buffers
            .load(Ordering::Relaxed),
        timestamp_fallbacks: stats.timestamp_fallbacks.load(Ordering::Relaxed),
    }
}

impl LinuxPortalSourceSelection {
    fn portal_source_types(self) -> SourceType {
        match self {
            Self::Monitor => SourceType::MONITOR,
            Self::Window => SourceType::WINDOW,
            Self::MonitorOrWindow => SourceType::MONITOR | SourceType::WINDOW,
        }
    }
}

pub fn start_portal_screen_capture(
    request: LinuxPortalScreenCaptureRequest,
) -> Result<LinuxPortalScreenCaptureSession, String> {
    let shared = Arc::new(PipeWireCaptureShared::new()?);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("could not create Portal runtime: {error}"))?;
    let (proxy, portal_session, portal_stream, remote_fd, close_watch) = runtime.block_on(
        open_portal_session(None, request.selection.portal_source_types()),
    )?;
    let source = capture_source(&portal_stream);
    let (control_sender, control_receiver) = mpsc::channel();
    let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
    let startup_sender = ready_sender.clone();
    let worker_shared = Arc::clone(&shared);
    let terminal_shared = Arc::clone(&shared);
    let portal_session_closed = close_watch.closed_flag();
    let mut session_cleanup =
        PortalSessionCleanup::new(portal_session, runtime, Arc::clone(&portal_session_closed));
    let worker = thread::Builder::new()
        .name("st-portal-scrn".to_owned())
        .spawn(move || {
            let result = receive_pipewire_stream_session_worker(
                portal_stream,
                remote_fd,
                control_receiver,
                ready_sender,
                worker_shared,
                Arc::clone(&portal_session_closed),
                session_cleanup.runtime(),
            );
            let result = combine_portal_session_close_result(result, session_cleanup.close());
            if let Err(error) = &result {
                if let Ok(mut terminal_error) = terminal_shared.terminal_error.lock() {
                    *terminal_error = Some(error.to_string());
                }
                let _ = startup_sender.send(Err(error.to_string()));
            }
            drop((proxy, close_watch, session_cleanup));
            result
        })
        .map_err(|error| format!("could not start Portal capture worker: {error}"))?;

    match ready_receiver.recv_timeout(PORTAL_CONTROL_TIMEOUT) {
        Ok(Ok(())) => Ok(LinuxPortalScreenCaptureSession {
            source,
            shared,
            control_sender: Some(control_sender),
            worker: Some(worker),
            stopped: false,
        }),
        Ok(Err(error)) => {
            let _ = control_sender.send(PipeWireScreenCaptureControl::Stop);
            let _ = worker.join();
            Err(error)
        }
        Err(error) => {
            let _ = control_sender.send(PipeWireScreenCaptureControl::Stop);
            let _ = worker.join();
            Err(format!(
                "Portal PipeWire stream did not become active: {error}"
            ))
        }
    }
}

pub struct LinuxScreenCaptureResult {
    pub metrics: LinuxScreenCaptureMetrics,
    /// At most `SCREEN_FRAME_QUEUE_CAPACITY` recent mapped packed frames.
    pub frames: Vec<VideoFrame>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxScreenCaptureSource {
    pub pipewire_node_id: u32,
    pub pipewire_serial: Option<u64>,
    pub selected_source_kind: Option<LinuxPortalSourceKind>,
    pub portal_stream_id: Option<String>,
    pub portal_mapping_id: Option<String>,
    pub source_position: Option<(i32, i32)>,
    pub source_size: Option<(i32, i32)>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LinuxPortalSourceSelection {
    Monitor,
    Window,
    #[default]
    MonitorOrWindow,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LinuxPortalScreenCaptureRequest {
    pub selection: LinuxPortalSourceSelection,
}

#[derive(Debug)]
pub struct LinuxScreenCaptureError(pub String);

impl std::fmt::Display for LinuxScreenCaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for LinuxScreenCaptureError {}

pub struct LinuxPortalScreenCaptureSession {
    source: LinuxScreenCaptureSource,
    shared: Arc<PipeWireCaptureShared>,
    control_sender: Option<mpsc::Sender<PipeWireScreenCaptureControl>>,
    worker: Option<thread::JoinHandle<Result<(), PipeWireReceiveError>>>,
    stopped: bool,
}

impl LinuxPortalScreenCaptureSession {
    pub fn source(&self) -> &LinuxScreenCaptureSource {
        &self.source
    }

    pub fn metrics(&self) -> LinuxScreenCaptureMetrics {
        capture_metrics(&self.source, &self.shared.stats, &self.shared.frames, 0)
    }

    pub fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, LinuxScreenCaptureError> {
        if let Some(frame) = self.shared.frames.try_pop() {
            return Ok(Some(frame));
        }
        if let Some(error) = self
            .shared
            .terminal_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
        {
            return Err(LinuxScreenCaptureError(error));
        }
        Ok(None)
    }

    pub fn stop(&mut self) -> Result<(), LinuxScreenCaptureError> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        while self.shared.frames.try_pop().is_some() {}
        if let Some(control) = self.control_sender.take() {
            let _ = control.send(PipeWireScreenCaptureControl::Stop);
        }
        if let Some(worker) = self.worker.take() {
            match worker.join() {
                Ok(Ok(())) => Ok(()),
                Ok(Err(PipeWireReceiveError::PortalSessionClosed { .. })) => Ok(()),
                Ok(Err(error)) => Err(LinuxScreenCaptureError(error.to_string())),
                Err(_) => Err(LinuxScreenCaptureError(
                    "Portal PipeWire capture worker panicked".into(),
                )),
            }
        } else {
            Ok(())
        }
    }

    pub fn pause(&mut self) -> Result<(), LinuxScreenCaptureError> {
        self.set_paused(true)
    }

    pub fn resume(&mut self) -> Result<(), LinuxScreenCaptureError> {
        self.set_paused(false)
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), LinuxScreenCaptureError> {
        if self.stopped {
            return Err(LinuxScreenCaptureError(
                "cannot pause or resume a stopped Portal session".into(),
            ));
        }
        if self.shared.stats.stream_interrupted.load(Ordering::Acquire) {
            let reason = self
                .shared
                .terminal_error
                .lock()
                .ok()
                .and_then(|error| error.clone())
                .unwrap_or_else(|| "PipeWire screen stream was interrupted".to_owned());
            return Err(LinuxScreenCaptureError(reason));
        }
        if self.shared.stats.stream_paused.load(Ordering::Acquire) == paused {
            return Ok(());
        }
        let (response_sender, response_receiver) = mpsc::sync_channel(1);
        self.control_sender
            .as_ref()
            .ok_or_else(|| LinuxScreenCaptureError("Portal control channel is closed".into()))?
            .send(PipeWireScreenCaptureControl::SetPaused {
                paused,
                response: response_sender,
            })
            .map_err(|error| {
                LinuxScreenCaptureError(format!("could not send PipeWire pause command: {error}"))
            })?;
        match response_receiver.recv_timeout(PORTAL_STREAM_CONTROL_RESPONSE_TIMEOUT) {
            Ok(Ok(())) => {
                if paused {
                    while self.shared.frames.try_pop().is_some() {}
                }
                Ok(())
            }
            Ok(Err(error)) => Err(LinuxScreenCaptureError(error)),
            Err(error) => Err(LinuxScreenCaptureError(format!(
                "PipeWire stream did not confirm the requested pause state: {error}"
            ))),
        }
    }
}

impl Drop for LinuxPortalScreenCaptureSession {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone, Copy, Default)]
struct PortalPlaneView {
    address: usize,
    length: usize,
    row_stride: usize,
    allocation_base: usize,
    allocation_size: usize,
    allocation_offset: usize,
    dma_buf: Option<NativeDmaBufPlaneDescriptor>,
}

#[derive(Clone, Copy, Default)]
struct PortalFrameView {
    planes: [PortalPlaneView; 2],
    plane_count: usize,
}

#[derive(Clone, Copy, Default)]
struct PortalBufferDataView {
    address: usize,
    size: usize,
    row_stride: usize,
    allocation_base: usize,
    allocation_size: usize,
    allocation_offset: usize,
    dma_buf: Option<NativeDmaBufPlaneDescriptor>,
}

#[cfg(feature = "test-fault-injection")]
struct PortalTestOwnedMapping {
    address: usize,
    size: usize,
}

#[cfg(feature = "test-fault-injection")]
unsafe impl Send for PortalTestOwnedMapping {}
#[cfg(feature = "test-fault-injection")]
unsafe impl Sync for PortalTestOwnedMapping {}

#[cfg(feature = "test-fault-injection")]
impl Drop for PortalTestOwnedMapping {
    fn drop(&mut self) {
        // SAFETY: created by mmap for exactly this address and length.
        unsafe { libc::munmap(self.address as *mut libc::c_void, self.size) };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct LinuxPortalHostAllocation {
    pub base: usize,
    pub size: usize,
    pub plane_offset: usize,
}

type PortalGpuImportCache = Mutex<HashMap<(u64, usize, usize), Arc<dyn Any + Send + Sync>>>;

/// A borrowed view into an already mapped PipeWire buffer retained until its
/// last VideoFrame lease is dropped.
pub struct LinuxPortalNativeVideoFrame {
    view: UnsafeCell<PortalFrameView>,
    buffer_id: usize,
    leases: AtomicUsize,
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding_buffers: Arc<AtomicUsize>,
    stats: Arc<CaptureStats>,
    gpu_import_cache: PortalGpuImportCache,
    #[cfg(feature = "test-fault-injection")]
    _test_owned_bytes: Option<Arc<[u8]>>,
    #[cfg(feature = "test-fault-injection")]
    _test_owned_mapping: Option<Arc<PortalTestOwnedMapping>>,
}

impl LinuxPortalNativeVideoFrame {
    fn new(
        buffer_id: usize,
        release_queue: Arc<ArrayQueue<usize>>,
        outstanding_buffers: Arc<AtomicUsize>,
        stats: Arc<CaptureStats>,
    ) -> Self {
        Self {
            view: UnsafeCell::new(PortalFrameView::default()),
            buffer_id,
            leases: AtomicUsize::new(0),
            release_queue,
            outstanding_buffers,
            stats,
            gpu_import_cache: Mutex::new(HashMap::new()),
            #[cfg(feature = "test-fault-injection")]
            _test_owned_bytes: None,
            #[cfg(feature = "test-fault-injection")]
            _test_owned_mapping: None,
        }
    }

    pub fn plane_bytes(&self, index: usize) -> Option<&[u8]> {
        // SAFETY: the last VideoFrame lease queues this buffer back to the
        // worker; PipeWire cannot reuse it while this borrowed view is live.
        let view = unsafe { *self.view.get() };
        let plane = *view
            .planes
            .get(index)
            .filter(|_| index < view.plane_count)?;
        if plane.address == 0 {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(plane.address as *const u8, plane.length) })
    }

    pub fn plane_count(&self) -> usize {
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

    pub fn plane_row_stride(&self, index: usize) -> Option<usize> {
        let view = unsafe { *self.view.get() };
        view.planes
            .get(index)
            .filter(|_| index < view.plane_count)
            .map(|plane| plane.row_stride)
    }

    pub(crate) fn host_allocation(&self, index: usize) -> Option<LinuxPortalHostAllocation> {
        // SAFETY: callers hold a live frame lease, so the PipeWire mapping and
        // its immutable per-frame view remain valid during processing.
        let view = unsafe { *self.view.get() };
        let plane = *view
            .planes
            .get(index)
            .filter(|_| index < view.plane_count)?;
        (plane.allocation_base != 0 && plane.allocation_size != 0).then_some(
            LinuxPortalHostAllocation {
                base: plane.allocation_base,
                size: plane.allocation_size,
                plane_offset: plane.allocation_offset,
            },
        )
    }

    pub(crate) fn get_or_create_gpu_import<T, F>(
        &self,
        key: (u64, usize, usize),
        create: F,
    ) -> Result<(Arc<T>, bool), String>
    where
        T: Any + Send + Sync,
        F: FnOnce() -> Result<Arc<T>, String>,
    {
        let mut cache = self
            .gpu_import_cache
            .lock()
            .map_err(|_| "Portal Vulkan host-import cache was poisoned".to_owned())?;
        if let Some(existing) = cache.get(&key) {
            return Arc::clone(existing)
                .downcast::<T>()
                .map(|cached| (cached, true))
                .map_err(|_| "Portal Vulkan host-import cache type mismatch".to_owned());
        }
        let imported = create()?;
        cache.insert(key, imported.clone());
        Ok((imported, false))
    }

    fn clear_gpu_import_cache(&self) {
        if let Ok(mut cache) = self.gpu_import_cache.lock() {
            cache.clear();
        }
    }

    unsafe fn update(&self, view: PortalFrameView) {
        // SAFETY: caller owns the dequeued buffer and confirms no frame lease.
        unsafe { *self.view.get() = view };
    }
}

// SAFETY: the mapped PipeWire memory is immutable until its buffer is queued
// back by the owning PipeWire worker after the final frame lease.
unsafe impl Send for LinuxPortalNativeVideoFrame {}
// SAFETY: same invariant as Send; readers only access bytes through a live
// frame borrow, while updates happen before the frame is published.
unsafe impl Sync for LinuxPortalNativeVideoFrame {}

impl NativeFrameResource for LinuxPortalNativeVideoFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::Opaque
    }

    fn device_identity(&self) -> Option<&str> {
        None
    }

    fn debug_label(&self) -> &str {
        "XDG Portal PipeWire screen buffer"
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
        if self.leases.fetch_sub(1, Ordering::AcqRel) == 1
            && self.release_queue.push(self.buffer_id).is_err()
        {
            self.stats
                .release_queue_overflows
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct CaptureStats {
    frames_received: AtomicU64,
    payload_bytes_received: AtomicU64,
    cpu_copy_bytes: AtomicU64,
    cpu_frames_copied: AtomicU64,
    cpu_mapped_frames: AtomicU64,
    cpu_mapped_bytes: AtomicU64,
    native_buffers_held: AtomicU64,
    native_buffers_released: AtomicU64,
    release_queue_overflows: AtomicU64,
    frame_copy_failures: AtomicU64,
    timestamp_metadata_buffers: AtomicU64,
    timestamp_pipewire_clock_buffers: AtomicU64,
    timestamp_host_monotonic_fallback_buffers: AtomicU64,
    timestamp_fallbacks: AtomicU64,
    sequence: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
    video_format_raw: AtomicU32,
    buffer_data: AtomicPipeWireBufferDataCounts,
    stream_interrupted: AtomicBool,
    stream_streaming: AtomicBool,
    stream_paused: AtomicBool,
    pause_requested: AtomicBool,
    startup_failed: AtomicBool,
    startup_error: Mutex<Option<String>>,
}

struct PipeWireCaptureShared {
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    terminal_error: Arc<Mutex<Option<String>>>,
}

impl PipeWireCaptureShared {
    fn new() -> Result<Self, String> {
        Ok(Self {
            frames: Arc::new(
                VideoFrameQueue::new(SCREEN_FRAME_QUEUE_CAPACITY)
                    .map_err(|error| error.to_string())?,
            ),
            stats: Arc::new(CaptureStats::default()),
            terminal_error: Arc::new(Mutex::new(None)),
        })
    }
}

#[derive(Default)]
struct AtomicPipeWireBufferDataCounts {
    invalid: AtomicU64,
    mem_ptr: AtomicU64,
    mem_fd: AtomicU64,
    dma_buf: AtomicU64,
    mem_id: AtomicU64,
    unknown: AtomicU64,
    first_unknown_raw_type: AtomicU32,
}

impl AtomicPipeWireBufferDataCounts {
    fn record(&self, data_type: spa::buffer::DataType) {
        let counter = match classify_pipewire_memory_type(data_type) {
            PipeWireMemoryType::Invalid => &self.invalid,
            PipeWireMemoryType::MemPtr => &self.mem_ptr,
            PipeWireMemoryType::MemFd => &self.mem_fd,
            PipeWireMemoryType::DmaBuf => &self.dma_buf,
            PipeWireMemoryType::MemId => &self.mem_id,
            PipeWireMemoryType::Unknown(raw_type) => {
                self.unknown.fetch_add(1, Ordering::Relaxed);
                let _ = self.first_unknown_raw_type.compare_exchange(
                    0,
                    raw_type,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
                return;
            }
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> PipeWireBufferDataCounts {
        let unknown = self.unknown.load(Ordering::Relaxed);
        PipeWireBufferDataCounts {
            invalid: self.invalid.load(Ordering::Relaxed),
            mem_ptr: self.mem_ptr.load(Ordering::Relaxed),
            mem_fd: self.mem_fd.load(Ordering::Relaxed),
            dma_buf: self.dma_buf.load(Ordering::Relaxed),
            mem_id: self.mem_id.load(Ordering::Relaxed),
            unknown,
            first_unknown_raw_type: (unknown > 0)
                .then(|| self.first_unknown_raw_type.load(Ordering::Relaxed)),
        }
    }
}

struct StreamUserData {
    negotiated_format: spa::param::video::VideoInfoRaw,
    stats: Arc<CaptureStats>,
    frames: Arc<VideoFrameQueue>,
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding_buffers: Arc<AtomicUsize>,
    capture_started: Instant,
    stream_lifecycle: PipeWireStreamLifecycle,
}

struct PortalDequeuedBuffer<'a> {
    stream: &'a pw::stream::Stream,
    pointer: usize,
    retained: bool,
}

impl<'a> PortalDequeuedBuffer<'a> {
    fn dequeue(stream: &'a pw::stream::Stream) -> Option<Self> {
        // SAFETY: the raw buffer must be returned to this stream after use.
        let buffer = unsafe { stream.dequeue_raw_buffer() };
        (!buffer.is_null()).then_some(Self {
            stream,
            pointer: buffer as usize,
            retained: false,
        })
    }

    fn raw(&self) -> *mut pw::sys::pw_buffer {
        self.pointer as *mut pw::sys::pw_buffer
    }

    fn retain(&mut self) {
        self.retained = true;
    }
}

impl Drop for PortalDequeuedBuffer<'_> {
    fn drop(&mut self) {
        if !self.retained {
            // SAFETY: pointer was dequeued from this stream and remains valid.
            unsafe { self.stream.queue_raw_buffer(self.raw()) };
        }
    }
}

enum PipeWireReceiveError {
    Interrupted { reason: String, elapsed: Duration },
    PortalSessionClosed { elapsed: Duration },
    Failed(String),
}

impl std::fmt::Display for PipeWireReceiveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Interrupted { reason, .. } | Self::Failed(reason) => formatter.write_str(reason),
            Self::PortalSessionClosed { .. } => {
                formatter.write_str("XDG ScreenCast session was closed while capture was active")
            }
        }
    }
}

fn combine_portal_session_close_result<T>(
    capture_result: Result<T, PipeWireReceiveError>,
    close_result: Result<(), String>,
) -> Result<T, PipeWireReceiveError> {
    match (capture_result, close_result) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(close_error)) => Err(PipeWireReceiveError::Failed(format!(
            "capture ended, but the Portal session could not be closed: {close_error}"
        ))),
        (Err(capture_error), Err(close_error)) => Err(PipeWireReceiveError::Failed(format!(
            "{capture_error}; Portal session cleanup also failed: {close_error}"
        ))),
    }
}

struct PortalSessionCloseWatch {
    closed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl PortalSessionCloseWatch {
    async fn spawn(
        connection: ashpd::zbus::Connection,
        session_path: ashpd::zbus::OwnedObjectPath,
    ) -> Result<Self, String> {
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|error| format!("Portal session watcher requires a Tokio runtime: {error}"))?;
        let closed = Arc::new(AtomicBool::new(false));
        let worker_closed = Arc::clone(&closed);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let (ready_sender, ready_receiver) = tokio::sync::oneshot::channel();
        let worker = runtime.spawn(async move {
            let session_proxy = match ashpd::zbus::Proxy::new(
                &connection,
                "org.freedesktop.portal.Desktop",
                session_path,
                "org.freedesktop.portal.Session",
            )
            .await
            {
                Ok(proxy) => proxy,
                Err(error) => {
                    let _ = ready_sender.send(Err(format!(
                        "could not open Portal session signal proxy: {error}"
                    )));
                    return;
                }
            };
            let signals = match session_proxy.receive_signal("Closed").await {
                Ok(signals) => signals,
                Err(error) => {
                    let _ = ready_sender.send(Err(format!(
                        "could not subscribe to Portal session closure: {error}"
                    )));
                    return;
                }
            };
            let _ = ready_sender.send(Ok(()));
            watch_portal_closed_signal(signals, worker_closed, worker_stop).await;
        });
        match tokio::time::timeout(PORTAL_CONTROL_TIMEOUT, ready_receiver).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => {
                worker.abort();
                return Err(error);
            }
            Ok(Err(error)) => {
                worker.abort();
                return Err(format!(
                    "Portal session watcher exited before subscribing: {error}"
                ));
            }
            Err(_) => {
                worker.abort();
                return Err("timed out subscribing to Portal session closure".into());
            }
        }
        Ok(Self {
            closed,
            stop,
            worker: Some(worker),
        })
    }

    fn closed_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.closed)
    }
}

impl Drop for PortalSessionCloseWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

struct PortalSessionCleanup {
    session: Option<Session<Screencast>>,
    runtime: tokio::runtime::Runtime,
    closed: Arc<AtomicBool>,
}

impl PortalSessionCleanup {
    fn new(
        session: Session<Screencast>,
        runtime: tokio::runtime::Runtime,
        closed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            session: Some(session),
            runtime,
            closed,
        }
    }

    fn runtime(&self) -> &tokio::runtime::Runtime {
        &self.runtime
    }

    fn close(&mut self) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            self.session.take();
            return Ok(());
        }
        let Some(session) = self.session.as_ref() else {
            return Ok(());
        };
        let result = self.runtime.block_on(close_portal_session(session));
        match result {
            Ok(()) => {
                self.session.take();
                Ok(())
            }
            Err(_) if self.closed.load(Ordering::Acquire) => {
                self.session.take();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for PortalSessionCleanup {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            eprintln!("failed to close XDG ScreenCast session during cleanup: {error}");
        }
    }
}

async fn close_portal_session(session: &Session<Screencast>) -> Result<(), String> {
    tokio::time::timeout(PORTAL_CONTROL_TIMEOUT, session.close())
        .await
        .map_err(|_| "timed out closing XDG ScreenCast session".to_owned())?
        .map_err(|error| format!("XDG ScreenCast session close failed: {error}"))
}

async fn preserve_portal_setup_error_after_close<F, Fut>(setup_error: String, close: F) -> String
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    match close().await {
        Ok(()) => setup_error,
        Err(close_error) => format!(
            "{setup_error}; failed to close Portal session after setup failure: {close_error}"
        ),
    }
}

fn portal_session_object_path(
    session: &Session<Screencast>,
) -> Result<ashpd::zbus::OwnedObjectPath, String> {
    let path = serde_json::to_value(session)
        .map_err(|error| format!("could not read Portal session object path: {error}"))?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Portal session did not serialize as an object path".to_owned())?;
    ashpd::zbus::OwnedObjectPath::try_from(path)
        .map_err(|error| format!("Portal returned an invalid session object path: {error}"))
}

async fn watch_portal_closed_signal<S>(signals: S, closed: Arc<AtomicBool>, stop: Arc<AtomicBool>)
where
    S: futures_util::Stream,
{
    let mut signals = Box::pin(signals);
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        match tokio::time::timeout(Duration::from_millis(50), signals.as_mut().next()).await {
            Ok(Some(_)) | Ok(None) => {
                closed.store(true, Ordering::Release);
                return;
            }
            Err(_) => continue,
        }
    }
}

enum PipeWireCaptureMode {
    Snapshot {
        duration: Duration,
        result_sender: mpsc::SyncSender<Result<LinuxScreenCaptureResult, PipeWireReceiveError>>,
    },
    Session {
        control_receiver: mpsc::Receiver<PipeWireScreenCaptureControl>,
        ready_sender: mpsc::SyncSender<Result<(), String>>,
        ready_notified: bool,
    },
}

enum PipeWireScreenCaptureControl {
    Stop,
    SetPaused {
        paused: bool,
        response: mpsc::SyncSender<Result<(), String>>,
    },
}

impl From<String> for PipeWireReceiveError {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl From<&str> for PipeWireReceiveError {
    fn from(reason: &str) -> Self {
        Self::Failed(reason.to_owned())
    }
}

/// Open the desktop's XDG ScreenCast picker and receive frames from its
/// PipeWire remote for a bounded duration. Returned frames retain their mapped
/// PipeWire buffers without copying until their final lease is dropped.
pub fn capture_portal_screencast(duration: Duration) -> Result<LinuxScreenCaptureResult, String> {
    capture_portal_screencast_inner(duration, None, SourceType::MONITOR | SourceType::WINDOW)
}

/// Open the XDG ScreenCast picker restricted to windows. The Portal backend
/// remains responsible for listing allowed windows and collecting consent.
pub fn capture_portal_window_screencast(
    duration: Duration,
) -> Result<LinuxScreenCaptureResult, String> {
    capture_portal_screencast_inner(duration, None, SourceType::WINDOW)
}

/// Open the Portal picker parented to a native Wayland window. This is used by
/// the opt-in visual lab harness so the compositor can place the system dialog
/// over the application that requested it.
pub fn capture_portal_screencast_with_wayland_parent<W>(
    duration: Duration,
    parent: &W,
) -> Result<LinuxScreenCaptureResult, String>
where
    W: HasWindowHandle + HasDisplayHandle,
{
    let window_handle = parent
        .window_handle()
        .map_err(|error| format!("could not read Portal parent window handle: {error}"))?;
    let display_handle = parent
        .display_handle()
        .map_err(|error| format!("could not read Portal parent display handle: {error}"))?;
    let (RawWindowHandle::Wayland(window_handle), RawDisplayHandle::Wayland(display_handle)) =
        (window_handle.as_raw(), display_handle.as_raw())
    else {
        return Err("Portal picker parent must be a native Wayland surface".into());
    };

    capture_portal_screencast_inner(
        duration,
        Some((window_handle, display_handle)),
        SourceType::MONITOR | SourceType::WINDOW,
    )
}

fn capture_portal_screencast_inner(
    duration: Duration,
    parent_handles: Option<(
        raw_window_handle::WaylandWindowHandle,
        raw_window_handle::WaylandDisplayHandle,
    )>,
    source_types: SourceType,
) -> Result<LinuxScreenCaptureResult, String> {
    if duration.is_zero() {
        return Err("screen capture duration must be greater than zero".into());
    }

    let mut recovery_attempts = 0;
    let mut capture_time_remaining = duration;
    loop {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not create Portal runtime: {error}"))?;
        let (proxy, session, stream, remote_fd, close_watch) = runtime.block_on(async {
            let parent = if let Some((window, display)) = parent_handles {
                let identifier = WindowIdentifier::from_raw_handle(
                    &RawWindowHandle::Wayland(window),
                    Some(&RawDisplayHandle::Wayland(display)),
                )
                .await
                .ok_or_else(|| "could not export the Wayland Portal parent surface".to_owned())?;
                Some(identifier)
            } else {
                None
            };
            open_portal_session(parent.as_ref(), source_types).await
        })?;

        match receive_pipewire_stream(
            stream,
            remote_fd,
            capture_time_remaining,
            proxy,
            session,
            close_watch,
            runtime,
        ) {
            Ok(mut result) => {
                result.metrics.recovery_attempts = recovery_attempts;
                return Ok(result);
            }
            Err(PipeWireReceiveError::Interrupted { reason, elapsed }) => {
                capture_time_remaining = capture_time_remaining.saturating_sub(elapsed);
                if capture_time_remaining.is_zero() {
                    return Err(format!(
                        "PipeWire stream was interrupted after the requested capture duration: {reason}"
                    ));
                }
                match choose_pipewire_recovery(
                    PipeWireFailureKind::StreamInterrupted,
                    recovery_attempts,
                ) {
                    PipeWireRecoveryAction::RecreatePortalSession => recovery_attempts += 1,
                    PipeWireRecoveryAction::Stop => {
                        return Err(format!(
                            "PipeWire stream remained interrupted after {recovery_attempts} Portal recovery attempt(s): {reason}"
                        ));
                    }
                }
            }
            Err(PipeWireReceiveError::Failed(reason)) => {
                return Err(reason);
            }
            Err(PipeWireReceiveError::PortalSessionClosed { elapsed }) => {
                return Err(format!(
                    "Portal session closed after {:.3}s; capture stopped without requesting new consent",
                    elapsed.as_secs_f64()
                ));
            }
        }
    }
}

async fn open_portal_session(
    parent: Option<&WindowIdentifier>,
    source_types: SourceType,
) -> Result<
    (
        Screencast,
        Session<Screencast>,
        ScreenCastStream,
        OwnedFd,
        PortalSessionCloseWatch,
    ),
    String,
> {
    let proxy = tokio::time::timeout(PORTAL_CONTROL_TIMEOUT, Screencast::new())
        .await
        .map_err(|_| "timed out connecting to the XDG ScreenCast portal".to_owned())?
        .map_err(|error| format!("XDG ScreenCast portal is unavailable: {error}"))?;
    let session = tokio::time::timeout(
        PORTAL_CONTROL_TIMEOUT,
        proxy.create_session(Default::default()),
    )
    .await
    .map_err(|_| "timed out creating the Portal session".to_owned())?
    .map_err(|error| format!("could not create Portal session: {error}"))?;
    let setup_result: Result<_, String> = async {
        let session_path = portal_session_object_path(&session)?;
        let close_watch =
            PortalSessionCloseWatch::spawn(proxy.connection().clone(), session_path).await?;
        tokio::time::timeout(
            PORTAL_CONTROL_TIMEOUT,
            proxy.select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::EMBEDDED)
                    .set_sources(source_types)
                    .set_multiple(false)
                    .set_restore_token(None)
                    .set_persist_mode(PersistMode::DoNot),
            ),
        )
        .await
        .map_err(|_| "timed out configuring Portal ScreenCast sources".to_owned())?
        .map_err(|error| format!("could not configure Portal sources: {error}"))?;

        let response = tokio::time::timeout(
            PORTAL_PICKER_TIMEOUT,
            proxy.start(&session, parent, Default::default()),
        )
        .await
        .map_err(|_| {
            format!(
                "Portal {:?} failed: timed out waiting for the system ScreenCast picker",
                PortalCaptureFailureStage::Timeout
            )
        })?
        .map_err(|error| format!("ScreenCast picker failed or was cancelled: {error}"))?
        .response()
        .map_err(|error| format!("ScreenCast request was not accepted: {error}"))?;
        let stream = response
            .streams()
            .first()
            .cloned()
            .ok_or_else(|| "Portal accepted the request but returned no stream".to_owned())?;
        if stream.pipe_wire_node_id() == 0 {
            return Err("Portal returned an invalid PipeWire node id (0)".into());
        }

        let remote_fd = tokio::time::timeout(
            PORTAL_CONTROL_TIMEOUT,
            proxy.open_pipe_wire_remote(&session, Default::default()),
        )
        .await
        .map_err(|_| "timed out opening the Portal PipeWire remote".to_owned())?
        .map_err(|error| format!("Portal did not provide a PipeWire remote FD: {error}"))?;
        Ok((stream, remote_fd, close_watch))
    }
    .await;

    match setup_result {
        Ok((stream, remote_fd, close_watch)) => {
            Ok((proxy, session, stream, remote_fd, close_watch))
        }
        Err(setup_error) => Err(preserve_portal_setup_error_after_close(setup_error, || {
            close_portal_session(&session)
        })
        .await),
    }
}

fn receive_pipewire_stream(
    portal_stream: ScreenCastStream,
    remote_fd: OwnedFd,
    duration: Duration,
    portal_proxy: Screencast,
    portal_session: Session<Screencast>,
    close_watch: PortalSessionCloseWatch,
    runtime: tokio::runtime::Runtime,
) -> Result<LinuxScreenCaptureResult, PipeWireReceiveError> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let portal_session_closed = close_watch.closed_flag();
    let mut session_cleanup =
        PortalSessionCleanup::new(portal_session, runtime, Arc::clone(&portal_session_closed));
    let shared = Arc::new(PipeWireCaptureShared::new().map_err(PipeWireReceiveError::Failed)?);
    let worker_shared = Arc::clone(&shared);
    thread::Builder::new()
        .name("st-portal-shot".to_owned())
        .spawn(move || {
            let result = receive_pipewire_stream_worker(
                portal_stream,
                remote_fd,
                PipeWireCaptureMode::Snapshot {
                    duration,
                    result_sender: sender.clone(),
                },
                worker_shared,
                Arc::clone(&portal_session_closed),
                session_cleanup.runtime(),
            );
            if let Err(error) = result {
                let _ = sender.send(Err(error));
            }
            if let Err(error) = session_cleanup.close() {
                eprintln!("failed to close XDG ScreenCast session after snapshot: {error}");
            }
            // Keep the Portal proxy and consent monitor alive while the worker
            // waits for every returned PipeWire frame lease to be released.
            drop((portal_proxy, close_watch, session_cleanup));
        })
        .map_err(|error| {
            PipeWireReceiveError::Failed(format!("could not start Portal capture worker: {error}"))
        })?;
    receiver
        .recv_timeout(duration.saturating_add(Duration::from_secs(10)))
        .map_err(|error| {
            PipeWireReceiveError::Failed(format!(
                "Portal PipeWire worker did not return a capture result: {error}"
            ))
        })?
}

fn receive_pipewire_stream_session_worker(
    portal_stream: ScreenCastStream,
    remote_fd: OwnedFd,
    control_receiver: mpsc::Receiver<PipeWireScreenCaptureControl>,
    ready_sender: mpsc::SyncSender<Result<(), String>>,
    shared: Arc<PipeWireCaptureShared>,
    portal_session_closed: Arc<AtomicBool>,
    runtime: &tokio::runtime::Runtime,
) -> Result<(), PipeWireReceiveError> {
    receive_pipewire_stream_worker(
        portal_stream,
        remote_fd,
        PipeWireCaptureMode::Session {
            control_receiver,
            ready_sender,
            ready_notified: false,
        },
        shared,
        portal_session_closed,
        runtime,
    )
}

fn receive_pipewire_stream_worker(
    portal_stream: ScreenCastStream,
    remote_fd: OwnedFd,
    mut mode: PipeWireCaptureMode,
    shared: Arc<PipeWireCaptureShared>,
    portal_session_closed: Arc<AtomicBool>,
    runtime: &tokio::runtime::Runtime,
) -> Result<(), PipeWireReceiveError> {
    let pipewire_node_id = portal_stream.pipe_wire_node_id();
    if pipewire_node_id == 0 {
        return Err("Portal returned an invalid PipeWire node id (0)".into());
    }
    pw::init();
    let mainloop = pw::main_loop::MainLoopBox::new(None)
        .map_err(|error| format!("could not create PipeWire main loop: {error}"))?;
    let context = pw::context::ContextBox::new(mainloop.loop_(), None)
        .map_err(|error| format!("could not create PipeWire context: {error}"))?;
    let core = context
        .connect_fd(remote_fd, None)
        .map_err(|error| format!("could not connect to Portal PipeWire remote: {error}"))?;
    let stats = Arc::clone(&shared.stats);
    let frames = Arc::clone(&shared.frames);
    let release_queue = Arc::new(ArrayQueue::new(16));
    let outstanding_buffers = Arc::new(AtomicUsize::new(0));
    let capture_started = Instant::now();
    let user_data = StreamUserData {
        negotiated_format: Default::default(),
        stats: Arc::clone(&stats),
        frames: Arc::clone(&frames),
        release_queue: Arc::clone(&release_queue),
        outstanding_buffers: Arc::clone(&outstanding_buffers),
        capture_started,
        stream_lifecycle: PipeWireStreamLifecycle::default(),
    };
    let stream_properties = properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };
    let stream = pw::stream::StreamBox::new(
        &core,
        "SuperiorTeams Native Media Engine screen capture",
        stream_properties,
    )
    .map_err(|error| format!("could not create PipeWire screen stream: {error}"))?;

    let listener = stream
        .add_local_listener_with_user_data(user_data)
        .add_buffer(|_, user_data, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: PipeWire owns the buffer until remove_buffer. We store a
            // persistent Arc to its native frame slot in user_data.
            unsafe {
                let slot = Arc::new(LinuxPortalNativeVideoFrame::new(
                    buffer as usize,
                    Arc::clone(&user_data.release_queue),
                    Arc::clone(&user_data.outstanding_buffers),
                    Arc::clone(&user_data.stats),
                ));
                (*buffer).user_data = Arc::into_raw(slot) as *mut std::ffi::c_void;
            }
        })
        .remove_buffer(|_, _, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: add_buffer installs exactly one persistent Arc pointer.
            unsafe {
                let raw = (*buffer).user_data as *const LinuxPortalNativeVideoFrame;
                if !raw.is_null() {
                    (*buffer).user_data = std::ptr::null_mut();
                    (*raw).clear_gpu_import_cache();
                    drop(Arc::from_raw(raw));
                }
            }
        })
        .state_changed(|_, user_data, _, new_state| {
            let state = match new_state {
                pw::stream::StreamState::Unconnected => PipeWireStreamState::Unconnected,
                pw::stream::StreamState::Connecting => PipeWireStreamState::Connecting,
                pw::stream::StreamState::Paused => PipeWireStreamState::Paused,
                pw::stream::StreamState::Streaming => PipeWireStreamState::Streaming,
                pw::stream::StreamState::Error(error) => {
                    if let Ok(mut startup_error) = user_data.stats.startup_error.lock() {
                        *startup_error = Some(error.clone());
                    }
                    PipeWireStreamState::Failed
                }
            };
            observe_screen_stream_state(
                &user_data.stats,
                &mut user_data.stream_lifecycle,
                state,
            );
        })
        .param_changed(|_, user_data, id, param| {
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
        })
        .process(|stream, user_data| {
            let Some(mut buffer) = PortalDequeuedBuffer::dequeue(stream) else {
                return;
            };
            // SAFETY: this raw buffer was just dequeued on this PipeWire stream.
            let raw = unsafe { &mut *buffer.raw() };
            let Some(spa_buffer) = (unsafe { raw.buffer.as_ref() }) else {
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            let data_count = spa_buffer.n_datas as usize;
            if !(1..=2).contains(&data_count) || spa_buffer.datas.is_null() {
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let header = unsafe {
                let metadata =
                    spa::sys::spa_buffer_find_meta(spa_buffer, spa::sys::SPA_META_Header);
                if metadata.is_null() || (*metadata).data.is_null() {
                    None
                } else {
                    Some(&*((*metadata).data as *const spa::sys::spa_meta_header))
                }
            };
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
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let callback_timestamp_ns = user_data
                .capture_started
                .elapsed()
                .as_nanos()
                .min(u128::from(u64::MAX)) as u64;
            let graph_time = super::audio_capture::sample_pipewire_graph_time(stream);
            let (timestamp_ns, timestamp_source) =
                super::audio_capture::resolve_pipewire_capture_timestamp(
                    header.map(|header| header.pts),
                    graph_time,
                    callback_timestamp_ns,
                );
            if timestamp_source == super::audio_capture::PipeWireTimestampSource::GraphClock {
                user_data
                    .stats
                    .timestamp_pipewire_clock_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if timestamp_source
                == super::audio_capture::PipeWireTimestampSource::HostMonotonicFallback
            {
                user_data
                    .stats
                    .timestamp_host_monotonic_fallback_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if matches!(
                timestamp_source,
                super::audio_capture::PipeWireTimestampSource::HostMonotonicFallback
                    | super::audio_capture::PipeWireTimestampSource::LocalFallback
            ) {
                user_data
                    .stats
                    .timestamp_fallbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            let size = user_data.negotiated_format.size();
            let planar = matches!(
                user_data.negotiated_format.format(),
                spa::param::video::VideoFormat::NV12 | spa::param::video::VideoFormat::P010_10LE
            );
            let Some((pixel_format, bit_depth, _)) = super::video_capture::pipewire_video_layout(
                user_data.negotiated_format.format(),
                size.width,
                size.height,
                data_count,
            ) else {
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            let plane_count = if planar { 2 } else { 1 };
            let plane_rows = [size.height as usize, size.height.div_ceil(2) as usize];
            let mut source_planes = [PortalBufferDataView::default(); 2];
            let mut source_payload_bytes = [0_u64; 2];
            let raw_data = unsafe { std::slice::from_raw_parts(spa_buffer.datas, data_count) };
            for index in 0..data_count {
                let data = &raw_data[index];
                let data_type = spa::buffer::DataType::from_raw(data.type_);
                user_data.stats.buffer_data.record(data_type);
                let dma_buf_fd = if data_type == spa::buffer::DataType::DmaBuf {
                    i32::try_from(data.fd).ok().filter(|fd| *fd >= 0)
                } else {
                    None
                };
                if !matches!(
                    data_type,
                    spa::buffer::DataType::MemPtr
                        | spa::buffer::DataType::MemFd
                        | spa::buffer::DataType::DmaBuf
                ) || (data_type == spa::buffer::DataType::DmaBuf && dma_buf_fd.is_none())
                {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let Some(chunk) = (unsafe { data.chunk.as_ref() }) else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let offset = chunk.offset as usize;
                let chunk_size = chunk.size as usize;
                let stride = usize::try_from(chunk.stride)
                    .ok()
                    .filter(|stride| *stride > 0);
                let rows = if planar && data_count == 2 {
                    plane_rows[index]
                } else if planar {
                    plane_rows[0].saturating_add(plane_rows[1])
                } else {
                    plane_rows[0]
                };
                let Some(row_stride) = stride else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let Some(required_size) = row_stride.checked_mul(rows) else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let Some(end) = offset.checked_add(required_size) else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                if chunk_size < required_size
                    || end > data.maxsize as usize
                    || chunk.flags as u32 & spa::sys::SPA_CHUNK_FLAG_CORRUPTED != 0
                    || (data.data.is_null() && data_type != spa::buffer::DataType::DmaBuf)
                {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let map_offset = usize::try_from(data.mapoffset).unwrap_or(usize::MAX);
                let Some(dma_offset) = map_offset.checked_add(offset) else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let address = if data.data.is_null() {
                    0
                } else {
                    unsafe { (data.data as *const u8).add(offset) as usize }
                };
                source_planes[index] = PortalBufferDataView {
                    address,
                    size: required_size,
                    row_stride,
                    allocation_base: if data.data.is_null() {
                        0
                    } else {
                        data.data as usize
                    },
                    allocation_size: data.maxsize as usize,
                    allocation_offset: offset,
                    dma_buf: dma_buf_fd.map(|fd| NativeDmaBufPlaneDescriptor {
                        fd,
                        offset: dma_offset,
                        row_stride,
                        size: required_size,
                        modifier: user_data.negotiated_format.modifier(),
                    }),
                };
                source_payload_bytes[index] = u64::from(chunk.size);
            }
            let mut planes = [PortalPlaneView::default(); 2];
            let mut layouts = Vec::with_capacity(plane_count);
            if planar && data_count == 1 {
                let source = source_planes[0];
                let Some(y_size) = source.row_stride.checked_mul(plane_rows[0]) else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let Some(uv_size) = source.row_stride.checked_mul(plane_rows[1]) else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                if y_size
                    .checked_add(uv_size)
                    .is_none_or(|total| total > source.size)
                {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let uv_dma_buf = match source.dma_buf {
                    Some(mut descriptor) => {
                        let Some(offset) = descriptor.offset.checked_add(y_size) else {
                            user_data
                                .stats
                                .frame_copy_failures
                                .fetch_add(1, Ordering::Relaxed);
                            return;
                        };
                        descriptor.offset = offset;
                        descriptor.size = uv_size;
                        Some(descriptor)
                    }
                    None => None,
                };
                let uv_address = if source.address == 0 {
                    0
                } else if let Some(address) = source.address.checked_add(y_size) {
                    address
                } else {
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                planes[0] = PortalPlaneView {
                    address: source.address,
                    length: y_size,
                    row_stride: source.row_stride,
                    allocation_base: source.allocation_base,
                    allocation_size: source.allocation_size,
                    allocation_offset: source.allocation_offset,
                    dma_buf: source.dma_buf.map(|mut descriptor| {
                        descriptor.size = y_size;
                        descriptor
                    }),
                };
                planes[1] = PortalPlaneView {
                    address: uv_address,
                    length: uv_size,
                    row_stride: source.row_stride,
                    allocation_base: source.allocation_base,
                    allocation_size: source.allocation_size,
                    allocation_offset: source.allocation_offset.saturating_add(y_size),
                    dma_buf: uv_dma_buf,
                };
                for index in 0..2 {
                    layouts.push(VideoPlaneLayout {
                        offset: None,
                        row_stride: planes[index].row_stride,
                        rows: plane_rows[index],
                    });
                }
            } else {
                for index in 0..plane_count {
                    let source = source_planes[index];
                    planes[index] = PortalPlaneView {
                        address: source.address,
                        length: source.size,
                        row_stride: source.row_stride,
                        allocation_base: source.allocation_base,
                        allocation_size: source.allocation_size,
                        allocation_offset: source.allocation_offset,
                        dma_buf: source.dma_buf,
                    };
                    layouts.push(VideoPlaneLayout {
                        offset: None,
                        row_stride: source.row_stride,
                        rows: plane_rows[index],
                    });
                }
            }
            let payload_bytes = source_payload_bytes[..data_count]
                .iter()
                .copied()
                .sum::<u64>();
            let slot_ptr = raw.user_data as *const LinuxPortalNativeVideoFrame;
            if slot_ptr.is_null() {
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
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            unsafe {
                slot.update(PortalFrameView {
                    planes,
                    plane_count,
                })
            };
            let format = VideoFormat {
                pixel_format,
                width: size.width,
                height: size.height,
                planes: layouts,
                colorimetry: Colorimetry::default(),
                bit_depth,
            };
            if format.validate(None).is_err() {
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let sequence = user_data.stats.sequence.fetch_add(1, Ordering::Relaxed);
            let frame = VideoFrame::from_native(
                VideoFrameMetadata {
                    sequence,
                    timestamp_ns,
                    clock_domain: match timestamp_source {
                        super::audio_capture::PipeWireTimestampSource::BufferMetadata => {
                            let node_id = stream.node_id();
                            if node_id == u32::MAX {
                                superiorteams_media_core::clock::TimestampClockDomain::Unknown
                            } else {
                                superiorteams_media_core::clock::TimestampClockDomain::StreamPresentation(
                                    u64::from(node_id),
                                )
                            }
                        }
                        super::audio_capture::PipeWireTimestampSource::GraphClock
                        | super::audio_capture::PipeWireTimestampSource::HostMonotonicFallback => {
                            superiorteams_media_core::clock::TimestampClockDomain::SystemMonotonic
                        }
                        super::audio_capture::PipeWireTimestampSource::LocalFallback => {
                            superiorteams_media_core::clock::TimestampClockDomain::Unknown
                        }
                    },
                    format,
                },
                slot,
            );
            match frame {
                Ok(frame) => {
                    buffer.retain();
                    let _ = user_data.frames.push_latest(frame);
                    if planes
                        .iter()
                        .take(plane_count)
                        .all(|plane| plane.address != 0)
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
                    user_data
                        .stats
                        .frame_copy_failures
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            user_data
                .stats
                .payload_bytes_received
                .fetch_add(payload_bytes, Ordering::Relaxed);
            user_data
                .stats
                .frames_received
                .fetch_add(1, Ordering::Relaxed);
        })
        .register()
        .map_err(|error| format!("could not register PipeWire stream callbacks: {error}"))?;

    let mut params_bytes = vec![video_format_pod_bytes()?];
    params_bytes.extend(super::video_capture::video_buffer_negotiation_params(None)?);
    let mut params = params_bytes
        .iter()
        .map(|bytes| {
            spa::pod::Pod::from_bytes(bytes)
                .ok_or_else(|| "could not build a PipeWire video parameter".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(pipewire_node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|error| format!("could not connect to Portal PipeWire node: {error}"))?;

    let mut failure = None;
    'capture: loop {
        if portal_session_closed.load(Ordering::Acquire) {
            failure = Some(PipeWireReceiveError::PortalSessionClosed {
                elapsed: capture_started.elapsed(),
            });
            break;
        }
        return_released_pipewire_buffers(&stream, &release_queue, &outstanding_buffers, &stats);
        let timeout = match &mut mode {
            PipeWireCaptureMode::Snapshot { duration, .. } => {
                let remaining = duration.saturating_sub(capture_started.elapsed());
                if remaining.is_zero() {
                    break;
                }
                remaining.min(Duration::from_millis(50))
            }
            PipeWireCaptureMode::Session {
                control_receiver, ..
            } => {
                loop {
                    match control_receiver.try_recv() {
                        Ok(PipeWireScreenCaptureControl::Stop)
                        | Err(mpsc::TryRecvError::Disconnected) => break 'capture,
                        Ok(PipeWireScreenCaptureControl::SetPaused { paused, response }) => {
                            let result = if stats.stream_interrupted.load(Ordering::Acquire) {
                                Err("cannot pause or resume an interrupted PipeWire stream".into())
                            } else {
                                stats.pause_requested.store(paused, Ordering::Release);
                                match stream.set_active(!paused) {
                                    Ok(()) => {
                                        let deadline =
                                            Instant::now() + PORTAL_STREAM_CONTROL_TIMEOUT;
                                        let mut result = Ok(());
                                        while stats.stream_paused.load(Ordering::Acquire) != paused
                                        {
                                            if stats.stream_interrupted.load(Ordering::Acquire) {
                                                result = Err(
                                                    "PipeWire stream was interrupted while changing pause state".into(),
                                                );
                                                break;
                                            }
                                            if Instant::now() >= deadline {
                                                result = Err(format!(
                                                    "PipeWire stream did not enter the requested {} state",
                                                    if paused { "paused" } else { "streaming" }
                                                ));
                                                break;
                                            }
                                            if mainloop.loop_().iterate(pw::loop_::Timeout::Finite(
                                                Duration::from_millis(10),
                                            )) < 0
                                            {
                                                result = Err(
                                                    "PipeWire main loop failed while changing pause state".into(),
                                                );
                                                break;
                                            }
                                            drive_portal_runtime_for(
                                                runtime,
                                                Duration::from_millis(1),
                                            );
                                            if portal_session_closed.load(Ordering::Acquire) {
                                                result = Err(
                                                    "XDG ScreenCast session was closed while capture was active".into(),
                                                );
                                                break;
                                            }
                                        }
                                        result
                                    }
                                    Err(error) => Err(format!(
                                        "could not change PipeWire stream active state: {error}"
                                    )),
                                }
                            };
                            if result.is_err() {
                                stats.pause_requested.store(
                                    stats.stream_paused.load(Ordering::Acquire),
                                    Ordering::Release,
                                );
                            }
                            let _ = response.send(result);
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
                Duration::from_millis(50)
            }
        };
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(timeout))
            < 0
        {
            failure = Some(PipeWireReceiveError::Interrupted {
                reason: "PipeWire main loop failed while receiving frames".into(),
                elapsed: capture_started.elapsed(),
            });
            break;
        }
        drive_portal_runtime_for(runtime, Duration::from_millis(1));
        if portal_session_closed.load(Ordering::Acquire) {
            failure = Some(PipeWireReceiveError::PortalSessionClosed {
                elapsed: capture_started.elapsed(),
            });
            break;
        }
        if stats.stream_interrupted.load(Ordering::Relaxed) {
            failure = Some(PipeWireReceiveError::Interrupted {
                reason: "PipeWire stream stopped after it had become active".into(),
                elapsed: capture_started.elapsed(),
            });
            break;
        }
        if stats.startup_failed.load(Ordering::Relaxed) {
            failure = Some(PipeWireReceiveError::Failed(startup_failure_reason(&stats)));
            break;
        }
        if let PipeWireCaptureMode::Session {
            ready_sender,
            ready_notified,
            ..
        } = &mut mode
            && !*ready_notified
            && stats.stream_streaming.load(Ordering::Acquire)
        {
            let _ = ready_sender.send(Ok(()));
            *ready_notified = true;
        }
    }

    if failure.is_none() {
        if portal_session_closed.load(Ordering::Acquire) {
            failure = Some(PipeWireReceiveError::PortalSessionClosed {
                elapsed: capture_started.elapsed(),
            });
        } else if stats.stream_interrupted.load(Ordering::Relaxed) {
            failure = Some(PipeWireReceiveError::Interrupted {
                reason: "PipeWire stream stopped after it had become active".into(),
                elapsed: capture_started.elapsed(),
            });
        } else if stats.startup_failed.load(Ordering::Relaxed) {
            failure = Some(PipeWireReceiveError::Failed(startup_failure_reason(&stats)));
        }
    }
    let _ = stream.set_active(false);
    if let Some(error) = failure {
        while frames.try_pop().is_some() {}
        while outstanding_buffers.load(Ordering::Acquire) > 0 {
            return_released_pipewire_buffers(&stream, &release_queue, &outstanding_buffers, &stats);
            let _ = mainloop
                .loop_()
                .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(10)));
            drive_portal_runtime_for(runtime, Duration::from_millis(1));
        }
        drop(listener);
        drop(stream);
        return Err(error);
    }

    match mode {
        PipeWireCaptureMode::Snapshot { result_sender, .. } => {
            let source = capture_source(&portal_stream);
            let metrics = capture_metrics(&source, &stats, &frames, 0);
            if metrics.frames_received == 0 {
                return Err(PipeWireReceiveError::Failed(
                    "PipeWire stream started but delivered no frame during the interval".into(),
                ));
            }
            let mut captured_frames = Vec::with_capacity(frames.metrics().queued);
            while let Some(frame) = frames.try_pop() {
                captured_frames.push(frame);
            }
            let result = LinuxScreenCaptureResult {
                metrics,
                frames: captured_frames,
            };
            if let Err(error) = result_sender.send(Ok(result)) {
                drop(error.0);
            }
        }
        PipeWireCaptureMode::Session { .. } => while frames.try_pop().is_some() {},
    }
    while outstanding_buffers.load(Ordering::Acquire) > 0 {
        return_released_pipewire_buffers(&stream, &release_queue, &outstanding_buffers, &stats);
        let _ = mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(10)));
    }
    drop(listener);
    drop(stream);
    Ok(())
}

fn drive_portal_runtime_for(runtime: &tokio::runtime::Runtime, duration: Duration) {
    runtime.block_on(async move {
        tokio::time::sleep(duration).await;
    });
}

fn return_released_pipewire_buffers(
    stream: &pw::stream::Stream,
    release_queue: &ArrayQueue<usize>,
    outstanding_buffers: &AtomicUsize,
    stats: &CaptureStats,
) {
    while let Some(buffer_id) = release_queue.pop() {
        // SAFETY: the raw buffer is still owned by this live stream and its
        // final VideoFrame lease has ended before entering the release queue.
        unsafe { stream.queue_raw_buffer(buffer_id as *mut pw::sys::pw_buffer) };
        outstanding_buffers.fetch_sub(1, Ordering::AcqRel);
        stats
            .native_buffers_released
            .fetch_add(1, Ordering::Relaxed);
    }
}

fn startup_failure_reason(stats: &CaptureStats) -> String {
    let detail = stats
        .startup_error
        .lock()
        .ok()
        .and_then(|error| error.clone());
    match detail {
        Some(detail) if !detail.is_empty() => {
            format!("PipeWire stream entered an error state before becoming active: {detail}")
        }
        _ => "PipeWire stream entered an error state before becoming active".to_owned(),
    }
}

fn observe_screen_stream_state(
    stats: &CaptureStats,
    lifecycle: &mut PipeWireStreamLifecycle,
    state: PipeWireStreamState,
) {
    if state == PipeWireStreamState::Streaming {
        stats.stream_streaming.store(true, Ordering::Release);
        stats.stream_paused.store(false, Ordering::Release);
    } else if state == PipeWireStreamState::Paused {
        stats.stream_streaming.store(false, Ordering::Release);
        stats.stream_paused.store(true, Ordering::Release);
    }
    let intentional_pause =
        state == PipeWireStreamState::Paused && stats.pause_requested.load(Ordering::Acquire);
    if !intentional_pause {
        lifecycle.observe(state);
    }
    if lifecycle.was_interrupted() {
        stats.stream_interrupted.store(true, Ordering::Relaxed);
    }
    if lifecycle.failed_before_first_frame() {
        stats.startup_failed.store(true, Ordering::Relaxed);
    }
}

fn video_format_pod_bytes() -> Result<Vec<u8>, String> {
    let object = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaType,
            Id,
            spa::param::format::MediaType::Video
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaSubtype,
            Id,
            spa::param::format::MediaSubtype::Raw
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            spa::param::video::VideoFormat::NV12,
            spa::param::video::VideoFormat::P010_10LE,
            spa::param::video::VideoFormat::RGBA,
            spa::param::video::VideoFormat::BGRA,
            spa::param::video::VideoFormat::YUY2,
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1280,
                height: 720
            },
            spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            spa::utils::Rectangle {
                width: 4096,
                height: 4096
            }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 25, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction {
                num: 1000,
                denom: 1
            }
        ),
    );
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map_err(|error| format!("could not serialize PipeWire video format: {error}"))?
    .0
    .into_inner();
    Ok(bytes)
}

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    use super::*;

    #[derive(Clone, Debug)]
    pub enum PortalSessionStopWorkerExit {
        PortalClosed,
        SourceLost(String),
        Failed(String),
        Panic,
    }

    #[derive(Debug)]
    pub struct PortalSessionStopObservations {
        pub terminal_capture_error: Option<String>,
        pub first_stop_error: Option<String>,
        pub second_stop_error: Option<String>,
    }

    pub fn stop_synthetic_portal_session(
        worker_exit: PortalSessionStopWorkerExit,
    ) -> Result<PortalSessionStopObservations, String> {
        let shared = Arc::new(PipeWireCaptureShared::new()?);
        let terminal_error = match &worker_exit {
            PortalSessionStopWorkerExit::PortalClosed => {
                Some("XDG ScreenCast session was closed while capture was active".to_owned())
            }
            PortalSessionStopWorkerExit::SourceLost(reason) => Some(reason.clone()),
            PortalSessionStopWorkerExit::Failed(reason) => Some(reason.clone()),
            PortalSessionStopWorkerExit::Panic => None,
        };
        if let Some(error) = terminal_error.as_ref() {
            *shared
                .terminal_error
                .lock()
                .map_err(|_| "synthetic terminal-error lock was poisoned".to_owned())? =
                Some(error.clone());
        }

        let worker = std::thread::spawn(move || match worker_exit {
            PortalSessionStopWorkerExit::PortalClosed => {
                Err(PipeWireReceiveError::PortalSessionClosed {
                    elapsed: Duration::from_millis(10),
                })
            }
            PortalSessionStopWorkerExit::SourceLost(reason) => {
                Err(PipeWireReceiveError::Interrupted {
                    reason,
                    elapsed: Duration::from_millis(10),
                })
            }
            PortalSessionStopWorkerExit::Failed(reason) => {
                Err(PipeWireReceiveError::Failed(reason))
            }
            PortalSessionStopWorkerExit::Panic => panic!("synthetic Portal worker panic"),
        });
        let mut session = LinuxPortalScreenCaptureSession {
            source: LinuxScreenCaptureSource {
                pipewire_node_id: 1,
                pipewire_serial: None,
                selected_source_kind: None,
                portal_stream_id: None,
                portal_mapping_id: None,
                source_position: None,
                source_size: None,
            },
            shared,
            control_sender: None,
            worker: Some(worker),
            stopped: false,
        };

        let terminal_capture_error = session
            .try_next_screen_frame()
            .err()
            .map(|error| error.to_string());
        let first_stop_error = session.stop().err().map(|error| error.to_string());
        let second_stop_error = session.stop().err().map(|error| error.to_string());
        Ok(PortalSessionStopObservations {
            terminal_capture_error,
            first_stop_error,
            second_stop_error,
        })
    }

    pub fn mapped_bgra_portal_frame(
        metadata: VideoFrameMetadata,
        bytes: Arc<[u8]>,
    ) -> Result<VideoFrame, String> {
        if metadata.format.pixel_format != PixelFormat::Bgra8 {
            return Err("synthetic Portal mapped frame requires BGRA8 pixels".into());
        }
        if metadata.format.planes.len() != 1 {
            return Err("synthetic Portal mapped BGRA frame requires exactly one plane".into());
        }
        metadata
            .format
            .validate(Some(bytes.len()))
            .map_err(|error| format!("invalid synthetic Portal BGRA frame: {error:?}"))?;

        let plane = &metadata.format.planes[0];
        let native = Arc::new(LinuxPortalNativeVideoFrame {
            view: UnsafeCell::new(PortalFrameView {
                planes: [
                    PortalPlaneView {
                        address: bytes.as_ptr() as usize,
                        length: bytes.len(),
                        row_stride: plane.row_stride,
                        allocation_base: bytes.as_ptr() as usize,
                        allocation_size: bytes.len(),
                        allocation_offset: 0,
                        dma_buf: None,
                    },
                    PortalPlaneView::default(),
                ],
                plane_count: 1,
            }),
            buffer_id: 0,
            leases: AtomicUsize::new(0),
            release_queue: Arc::new(ArrayQueue::new(1)),
            outstanding_buffers: Arc::new(AtomicUsize::new(0)),
            stats: Arc::new(CaptureStats::default()),
            gpu_import_cache: Mutex::new(HashMap::new()),
            _test_owned_bytes: Some(bytes),
            _test_owned_mapping: None,
        });
        let resource: Arc<dyn NativeFrameResource> = native;
        VideoFrame::from_native(metadata, resource)
            .map_err(|error| format!("could not construct synthetic Portal frame: {error:?}"))
    }

    pub fn mapped_bgra_portal_frame_page_aligned(
        metadata: VideoFrameMetadata,
        bytes: &[u8],
    ) -> Result<VideoFrame, String> {
        if metadata.format.pixel_format != PixelFormat::Bgra8 {
            return Err("synthetic Portal mapped frame requires BGRA8 pixels".into());
        }
        if metadata.format.planes.len() != 1 {
            return Err("synthetic Portal mapped BGRA frame requires exactly one plane".into());
        }
        metadata
            .format
            .validate(Some(bytes.len()))
            .map_err(|error| format!("invalid synthetic Portal BGRA frame: {error:?}"))?;
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        let page_size = usize::try_from(page_size)
            .ok()
            .filter(|size| *size > 0)
            .ok_or_else(|| "could not determine the host page size".to_owned())?;
        let allocation_size = bytes
            .len()
            .checked_add(page_size - 1)
            .map(|rounded| rounded / page_size * page_size)
            .ok_or_else(|| "synthetic Portal mapping size overflow".to_owned())?;
        // SAFETY: anonymous mmap returns page-aligned storage that remains
        // alive in PortalTestOwnedMapping until the native frame is dropped.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                allocation_size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if address == libc::MAP_FAILED {
            return Err(format!(
                "could not allocate a page-aligned synthetic Portal mapping: {}",
                std::io::Error::last_os_error()
            ));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), address.cast::<u8>(), bytes.len());
        }
        let mapping = Arc::new(PortalTestOwnedMapping {
            address: address as usize,
            size: allocation_size,
        });
        let plane = &metadata.format.planes[0];
        let native = Arc::new(LinuxPortalNativeVideoFrame {
            view: UnsafeCell::new(PortalFrameView {
                planes: [
                    PortalPlaneView {
                        address: address as usize,
                        length: bytes.len(),
                        row_stride: plane.row_stride,
                        allocation_base: address as usize,
                        allocation_size,
                        allocation_offset: 0,
                        dma_buf: None,
                    },
                    PortalPlaneView::default(),
                ],
                plane_count: 1,
            }),
            buffer_id: 0,
            leases: AtomicUsize::new(0),
            release_queue: Arc::new(ArrayQueue::new(1)),
            outstanding_buffers: Arc::new(AtomicUsize::new(0)),
            stats: Arc::new(CaptureStats::default()),
            gpu_import_cache: Mutex::new(HashMap::new()),
            _test_owned_bytes: None,
            _test_owned_mapping: Some(mapping),
        });
        let resource: Arc<dyn NativeFrameResource> = native;
        VideoFrame::from_native(metadata, resource)
            .map_err(|error| format!("could not construct synthetic Portal frame: {error:?}"))
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct ScreenStreamStateSnapshot {
        pub streaming: bool,
        pub paused: bool,
        pub interrupted: bool,
    }

    pub fn observe_screen_stream_states(
        events: &[(PipeWireStreamState, bool)],
    ) -> Vec<ScreenStreamStateSnapshot> {
        let stats = CaptureStats::default();
        let mut lifecycle = PipeWireStreamLifecycle::default();
        events
            .iter()
            .map(|(state, pause_requested)| {
                stats
                    .pause_requested
                    .store(*pause_requested, Ordering::Release);
                observe_screen_stream_state(&stats, &mut lifecycle, *state);
                ScreenStreamStateSnapshot {
                    streaming: stats.stream_streaming.load(Ordering::Acquire),
                    paused: stats.stream_paused.load(Ordering::Acquire),
                    interrupted: stats.stream_interrupted.load(Ordering::Acquire),
                }
            })
            .collect()
    }

    pub async fn watch_closed_signal<S>(signals: S, closed: Arc<AtomicBool>, stop: Arc<AtomicBool>)
    where
        S: futures_util::Stream,
    {
        watch_portal_closed_signal(signals, closed, stop).await;
    }

    pub async fn preserve_setup_error_after_close<F, Fut>(setup_error: String, close: F) -> String
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        preserve_portal_setup_error_after_close(setup_error, close).await
    }

    pub fn live_session_close_subscription_is_installed() -> Result<bool, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not create Portal runtime: {error}"))?;
        let (proxy, session, watch) = runtime.block_on(async {
            let proxy = tokio::time::timeout(PORTAL_CONTROL_TIMEOUT, Screencast::new())
                .await
                .map_err(|_| "timed out connecting to the XDG ScreenCast portal".to_owned())?
                .map_err(|error| format!("ScreenCast Portal was unavailable: {error}"))?;
            let session = tokio::time::timeout(
                PORTAL_CONTROL_TIMEOUT,
                proxy.create_session(Default::default()),
            )
            .await
            .map_err(|_| "timed out creating the Portal session".to_owned())?
            .map_err(|error| format!("Portal session creation failed: {error}"))?;
            let session_path = portal_session_object_path(&session)?;
            let watch =
                PortalSessionCloseWatch::spawn(proxy.connection().clone(), session_path).await?;
            Ok::<_, String>((proxy, session, watch))
        })?;
        let was_closed_before_client_close = watch.closed_flag().load(Ordering::Acquire);

        // Session.Close removes the object without emitting Closed; the Portal
        // signal is reserved for sessions terminated by the service/compositor.
        let mut cleanup = PortalSessionCleanup::new(session, runtime, watch.closed_flag());
        cleanup.close()?;
        drop((proxy, watch, cleanup));
        Ok(!was_closed_before_client_close)
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct LivePortalSessionReopenObservations {
        pub first_session_open_before_close: bool,
        pub reopened_session_open_before_close: bool,
    }

    pub fn live_portal_session_can_reopen_after_close()
    -> Result<LivePortalSessionReopenObservations, String> {
        let create_session = || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("could not create Portal runtime: {error}"))?;
            let (proxy, session, watch) = runtime.block_on(async {
                let proxy = tokio::time::timeout(PORTAL_CONTROL_TIMEOUT, Screencast::new())
                    .await
                    .map_err(|_| "timed out connecting to the XDG ScreenCast portal".to_owned())?
                    .map_err(|error| format!("ScreenCast Portal was unavailable: {error}"))?;
                let session = tokio::time::timeout(
                    PORTAL_CONTROL_TIMEOUT,
                    proxy.create_session(Default::default()),
                )
                .await
                .map_err(|_| "timed out creating the Portal session".to_owned())?
                .map_err(|error| format!("Portal session creation failed: {error}"))?;
                let session_path = portal_session_object_path(&session)?;
                let watch =
                    PortalSessionCloseWatch::spawn(proxy.connection().clone(), session_path)
                        .await?;
                Ok::<_, String>((proxy, session, watch))
            })?;
            Ok::<_, String>((proxy, session, watch, runtime))
        };

        let (first_proxy, first_session, first_watch, first_runtime) = create_session()?;
        let first_session_open_before_close = !first_watch.closed_flag().load(Ordering::Acquire);
        let mut first_cleanup =
            PortalSessionCleanup::new(first_session, first_runtime, first_watch.closed_flag());
        first_cleanup.close()?;
        drop((first_proxy, first_watch, first_cleanup));

        // A second Portal session proves the service accepts a fresh session
        // after the first consent session has been explicitly closed.
        let (reopened_proxy, reopened_session, reopened_watch, reopened_runtime) =
            create_session()?;
        let reopened_session_open_before_close =
            !reopened_watch.closed_flag().load(Ordering::Acquire);
        let mut reopened_cleanup = PortalSessionCleanup::new(
            reopened_session,
            reopened_runtime,
            reopened_watch.closed_flag(),
        );
        reopened_cleanup.close()?;
        drop((reopened_proxy, reopened_watch, reopened_cleanup));

        Ok(LivePortalSessionReopenObservations {
            first_session_open_before_close,
            reopened_session_open_before_close,
        })
    }
}
