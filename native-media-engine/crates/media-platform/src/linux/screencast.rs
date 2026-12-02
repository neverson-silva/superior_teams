use ashpd::WindowIdentifier;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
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
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameError, VideoFrameMetadata,
    VideoPlaneLayout,
};
use superiorteams_media_core::linux::{
    PipeWireFailureKind, PipeWireRecoveryAction, PipeWireStreamLifecycle, PipeWireStreamState,
    PortalCaptureFailureStage, choose_pipewire_recovery,
};
use superiorteams_media_core::video_queue::VideoFrameQueue;

const SCREEN_FRAME_QUEUE_CAPACITY: usize = 4;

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
        spa::param::video::VideoFormat::BGRx | spa::param::video::VideoFormat::BGRA => {
            PixelFormat::Bgra8
        }
        spa::param::video::VideoFormat::RGBx | spa::param::video::VideoFormat::RGBA => {
            PixelFormat::Rgba8
        }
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LinuxScreenCaptureMetrics {
    pub pipewire_node_id: u32,
    pub pipewire_serial: Option<u64>,
    pub frames_received: u64,
    pub payload_bytes_received: u64,
    /// Bytes copied from mapped MemPtr/MemFd buffers into owned CPU frames.
    pub cpu_copy_bytes: u64,
    pub cpu_frames_copied: u64,
    pub frame_copy_failures: u64,
    pub queue_dropped_oldest: u64,
    pub width: u32,
    pub height: u32,
    pub video_format_raw: u32,
    /// Memory types actually attached to received buffers; this does not prove GPU import.
    pub buffer_data: PipeWireBufferDataCounts,
    /// Number of bounded Portal session recreations after a PipeWire interruption.
    pub recovery_attempts: u8,
}

pub struct LinuxScreenCaptureResult {
    pub metrics: LinuxScreenCaptureMetrics,
    /// At most `SCREEN_FRAME_QUEUE_CAPACITY` recent mapped packed frames.
    pub frames: Vec<VideoFrame>,
}

#[derive(Default)]
struct CaptureStats {
    frames_received: AtomicU64,
    payload_bytes_received: AtomicU64,
    cpu_copy_bytes: AtomicU64,
    cpu_frames_copied: AtomicU64,
    frame_copy_failures: AtomicU64,
    sequence: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
    video_format_raw: AtomicU32,
    buffer_data: AtomicPipeWireBufferDataCounts,
    stream_interrupted: AtomicBool,
    startup_failed: AtomicBool,
    startup_error: Mutex<Option<String>>,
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
    capture_started: Instant,
    stream_lifecycle: PipeWireStreamLifecycle,
}

enum PipeWireReceiveError {
    Interrupted { reason: String, elapsed: Duration },
    Failed(String),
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
/// PipeWire remote for a bounded duration. It retains a bounded set of recent
/// packed CPU frames from already mapped MemPtr/MemFd buffers. DMA-BUF frames
/// remain unimported and are reported by storage type; no CPU mapping is
/// requested from PipeWire.
pub fn capture_portal_screencast(duration: Duration) -> Result<LinuxScreenCaptureResult, String> {
    capture_portal_screencast_inner(duration, None)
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

    capture_portal_screencast_inner(duration, Some((window_handle, display_handle)))
}

fn capture_portal_screencast_inner(
    duration: Duration,
    parent_handles: Option<(
        raw_window_handle::WaylandWindowHandle,
        raw_window_handle::WaylandDisplayHandle,
    )>,
) -> Result<LinuxScreenCaptureResult, String> {
    if duration.is_zero() {
        return Err("screen capture duration must be greater than zero".into());
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("could not create Portal runtime: {error}"))?;
    let mut recovery_attempts = 0;
    let mut capture_time_remaining = duration;
    loop {
        let (proxy, session, stream, remote_fd) = runtime.block_on(async {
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
            tokio::time::timeout(
                Duration::from_secs(120),
                open_portal_session(parent.as_ref()),
            )
            .await
            .map_err(|_| {
                format!(
                    "Portal {:?} failed: timed out waiting for the system ScreenCast picker",
                    PortalCaptureFailureStage::Timeout
                )
            })?
        })?;

        match receive_pipewire_stream(stream, remote_fd, capture_time_remaining) {
            Ok(mut result) => {
                result.metrics.recovery_attempts = recovery_attempts;
                drop(session);
                drop(proxy);
                return Ok(result);
            }
            Err(PipeWireReceiveError::Interrupted { reason, elapsed }) => {
                drop(session);
                drop(proxy);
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
                drop(session);
                drop(proxy);
                return Err(reason);
            }
        }
    }
}

async fn open_portal_session(
    parent: Option<&WindowIdentifier>,
) -> Result<(Screencast, Session<Screencast>, ScreenCastStream, OwnedFd), String> {
    let proxy = Screencast::new()
        .await
        .map_err(|error| format!("XDG ScreenCast portal is unavailable: {error}"))?;
    let session = proxy
        .create_session(Default::default())
        .await
        .map_err(|error| format!("could not create Portal session: {error}"))?;
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::EMBEDDED)
                .set_sources(SourceType::MONITOR | SourceType::WINDOW)
                .set_multiple(false)
                .set_restore_token(None)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await
        .map_err(|error| format!("could not configure Portal sources: {error}"))?;

    let response = proxy
        .start(&session, parent, Default::default())
        .await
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

    let remote_fd = proxy
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .map_err(|error| format!("Portal did not provide a PipeWire remote FD: {error}"))?;
    Ok((proxy, session, stream, remote_fd))
}

fn receive_pipewire_stream(
    portal_stream: ScreenCastStream,
    remote_fd: OwnedFd,
    duration: Duration,
) -> Result<LinuxScreenCaptureResult, PipeWireReceiveError> {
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
    let stats = Arc::new(CaptureStats::default());
    let frames = Arc::new(
        VideoFrameQueue::new(SCREEN_FRAME_QUEUE_CAPACITY)
            .map_err(|error| PipeWireReceiveError::Failed(error.to_string()))?,
    );
    let capture_started = Instant::now();
    let user_data = StreamUserData {
        negotiated_format: Default::default(),
        stats: Arc::clone(&stats),
        frames: Arc::clone(&frames),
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

    let _listener = stream
        .add_local_listener_with_user_data(user_data)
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
            user_data.stream_lifecycle.observe(state);
            if user_data.stream_lifecycle.was_interrupted() {
                user_data
                    .stats
                    .stream_interrupted
                    .store(true, Ordering::Relaxed);
            }
            if user_data.stream_lifecycle.failed_before_first_frame() {
                user_data
                    .stats
                    .startup_failed
                    .store(true, Ordering::Relaxed);
            }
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
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let mut payload_bytes = 0_u64;
            let mut frame_copy_attempted = false;
            for data in buffer.datas_mut() {
                let data_type = data.type_();
                let chunk = data.chunk();
                let chunk_offset = chunk.offset();
                let chunk_size = chunk.size();
                let row_stride = chunk.stride();
                payload_bytes += u64::from(chunk_size);
                user_data.stats.buffer_data.record(data_type);

                if frame_copy_attempted
                    || !matches!(
                        data_type,
                        spa::buffer::DataType::MemPtr | spa::buffer::DataType::MemFd
                    )
                    || chunk_size == 0
                {
                    continue;
                }
                frame_copy_attempted = true;
                let Some(source) = data.data() else {
                    continue;
                };
                let size = user_data.negotiated_format.size();
                let sequence = user_data.stats.sequence.fetch_add(1, Ordering::Relaxed);
                match copy_pipewire_packed_video_frame(
                    sequence,
                    user_data
                        .capture_started
                        .elapsed()
                        .as_nanos()
                        .min(u64::MAX as u128) as u64,
                    user_data.negotiated_format.format(),
                    size.width,
                    size.height,
                    source,
                    chunk_offset,
                    chunk_size,
                    row_stride,
                ) {
                    Ok(frame) => {
                        user_data.stats.cpu_copy_bytes.fetch_add(
                            frame.cpu_bytes().map_or(0, |bytes| bytes.len()) as u64,
                            Ordering::Relaxed,
                        );
                        user_data
                            .stats
                            .cpu_frames_copied
                            .fetch_add(1, Ordering::Relaxed);
                        let _ = user_data.frames.push_latest(frame);
                    }
                    Err(_) => {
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
        .map_err(|error| format!("could not register PipeWire stream callbacks: {error}"))?;

    let format_bytes = video_format_pod_bytes()?;
    let format_pod = spa::pod::Pod::from_bytes(&format_bytes)
        .ok_or_else(|| "could not build the PipeWire video format parameter".to_owned())?;
    let mut params = [format_pod];
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(pipewire_node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|error| format!("could not connect to Portal PipeWire node: {error}"))?;

    let deadline = capture_started + duration;
    while Instant::now() < deadline {
        let wait = (deadline - Instant::now()).min(Duration::from_millis(50));
        if mainloop.loop_().iterate(pw::loop_::Timeout::Finite(wait)) < 0 {
            return Err(PipeWireReceiveError::Interrupted {
                reason: "PipeWire main loop failed while receiving frames".into(),
                elapsed: capture_started.elapsed(),
            });
        }
        if stats.stream_interrupted.load(Ordering::Relaxed) {
            return Err(PipeWireReceiveError::Interrupted {
                reason: "PipeWire stream stopped after it had become active".into(),
                elapsed: capture_started.elapsed(),
            });
        }
        if stats.startup_failed.load(Ordering::Relaxed) {
            return Err(PipeWireReceiveError::Failed(startup_failure_reason(&stats)));
        }
    }
    if stats.stream_interrupted.load(Ordering::Relaxed) {
        return Err(PipeWireReceiveError::Interrupted {
            reason: "PipeWire stream stopped after it had become active".into(),
            elapsed: capture_started.elapsed(),
        });
    }
    if stats.startup_failed.load(Ordering::Relaxed) {
        return Err(PipeWireReceiveError::Failed(startup_failure_reason(&stats)));
    }

    let metrics = LinuxScreenCaptureMetrics {
        pipewire_node_id: portal_stream.pipe_wire_node_id(),
        pipewire_serial: portal_stream.pipewire_serial(),
        frames_received: stats.frames_received.load(Ordering::Relaxed),
        payload_bytes_received: stats.payload_bytes_received.load(Ordering::Relaxed),
        cpu_copy_bytes: stats.cpu_copy_bytes.load(Ordering::Relaxed),
        cpu_frames_copied: stats.cpu_frames_copied.load(Ordering::Relaxed),
        frame_copy_failures: stats.frame_copy_failures.load(Ordering::Relaxed),
        queue_dropped_oldest: frames.metrics().dropped_oldest,
        width: stats.width.load(Ordering::Relaxed),
        height: stats.height.load(Ordering::Relaxed),
        video_format_raw: stats.video_format_raw.load(Ordering::Relaxed),
        buffer_data: stats.buffer_data.snapshot(),
        recovery_attempts: 0,
    };
    if metrics.frames_received == 0 {
        return Err(PipeWireReceiveError::Failed(
            "PipeWire stream started but delivered no frame during the interval".into(),
        ));
    }
    let mut captured_frames = Vec::with_capacity(frames.metrics().queued);
    while let Some(frame) = frames.try_pop() {
        captured_frames.push(frame);
    }
    Ok(LinuxScreenCaptureResult {
        metrics,
        frames: captured_frames,
    })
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
            spa::param::video::VideoFormat::RGB,
            spa::param::video::VideoFormat::RGB,
            spa::param::video::VideoFormat::RGBA,
            spa::param::video::VideoFormat::RGBx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::YUY2,
            spa::param::video::VideoFormat::I420,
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
