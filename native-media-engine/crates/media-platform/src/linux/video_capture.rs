//! Explicit capture from a PipeWire video source node.
//!
//! This path accepts only mapped packed raw frames. DMA-BUF and planar formats
//! are counted but not imported; accepted frames are copied to a bounded CPU
//! queue and the report records that transfer.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use pipewire as pw;
use pw::{properties::properties, spa};
use superiorteams_media_core::{
    frame::{
        Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
    video_queue::VideoFrameQueue,
};

use super::audio_capture::resolve_pipewire_timestamp;
use super::screencast::{
    PipeWireBufferDataCounts, PipeWireMemoryType, classify_pipewire_memory_type,
};

const VIDEO_FRAME_QUEUE_CAPACITY: usize = 4;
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
pub struct LinuxPipeWireVideoCaptureMetrics {
    pub stream_node_id: u32,
    pub frames_received: u64,
    pub payload_bytes_received: u64,
    pub cpu_copy_bytes: u64,
    pub cpu_frames_copied: u64,
    pub frame_copy_failures: u64,
    pub malformed_buffers: u64,
    pub queue_dropped_oldest: u64,
    pub timestamp_metadata_buffers: u64,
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

#[derive(Default)]
struct CaptureStats {
    stream_node_id: AtomicU32,
    stream_state: AtomicU32,
    stream_failed: AtomicBool,
    frames_received: AtomicU64,
    payload_bytes_received: AtomicU64,
    cpu_copy_bytes: AtomicU64,
    cpu_frames_copied: AtomicU64,
    frame_copy_failures: AtomicU64,
    malformed_buffers: AtomicU64,
    timestamp_metadata_buffers: AtomicU64,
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
    capture_started: Instant,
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
    if duration.is_zero() {
        return Err("PipeWire video capture duration must be greater than zero".into());
    }
    let target_object = target_object.trim();
    if target_object.is_empty() {
        return Err("PipeWire video target must be a node id, object serial, or node name".into());
    }

    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|error| format!("PipeWire main loop creation failed: {error}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|error| format!("PipeWire context creation failed: {error}"))?;
    let core = context
        .connect_rc(None)
        .map_err(|error| format!("PipeWire server connection failed: {error}"))?;
    let stats = Arc::new(CaptureStats::default());
    let frames = Arc::new(
        VideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY)
            .map_err(|error| format!("could not create video frame queue: {error}"))?,
    );
    let capture_started = Instant::now();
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
            capture_started,
        })
        .state_changed(|_, user_data, _, state| {
            let state_code = match state {
                pw::stream::StreamState::Unconnected => 0,
                pw::stream::StreamState::Connecting => 1,
                pw::stream::StreamState::Paused => 2,
                pw::stream::StreamState::Streaming => 3,
                pw::stream::StreamState::Error(_) => 4,
            };
            user_data
                .stats
                .stream_state
                .store(state_code, Ordering::Release);
            if state_code == 4 {
                user_data.stats.stream_failed.store(true, Ordering::Release);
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
            let header = buffer.find_meta::<spa::buffer::meta::MetaHeader>();
            if header.is_some() {
                user_data
                    .stats
                    .timestamp_metadata_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if header.is_some_and(|header| {
                header
                    .flags()
                    .contains(spa::buffer::meta::MetaHeaderFlags::CORRUPTED)
            }) {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let header_pts_ns = header.map(spa::buffer::meta::MetaHeader::pts);
            let callback_timestamp_ns = user_data
                .capture_started
                .elapsed()
                .as_nanos()
                .min(u128::from(u64::MAX)) as u64;
            let (timestamp_ns, used_fallback) =
                resolve_pipewire_timestamp(header_pts_ns, callback_timestamp_ns);
            if used_fallback {
                user_data
                    .stats
                    .timestamp_fallbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            let size = user_data.negotiated_format.size();
            let mut payload_bytes = 0_u64;
            let plane_count = buffer.datas_mut().len();
            let mut source_planes = Vec::with_capacity(plane_count);
            let mut mapping_failed = false;
            for data in buffer.datas_mut() {
                let data_type = data.type_();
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
                let (chunk_offset, chunk_size, row_stride) = {
                    let chunk = data.chunk();
                    (chunk.offset(), chunk.size(), chunk.stride())
                };
                payload_bytes = payload_bytes.saturating_add(u64::from(chunk_size));
                if data
                    .chunk()
                    .flags()
                    .contains(spa::buffer::ChunkFlags::CORRUPTED)
                {
                    user_data
                        .stats
                        .malformed_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    mapping_failed = true;
                    continue;
                }
                if chunk_size == 0 {
                    mapping_failed = true;
                    continue;
                }
                if !matches!(
                    data_type,
                    spa::buffer::DataType::MemPtr | spa::buffer::DataType::MemFd
                ) {
                    mapping_failed = true;
                    continue;
                }
                let Some(source) = data.data() else {
                    mapping_failed = true;
                    continue;
                };
                source_planes.push((&*source, chunk_offset, chunk_size, row_stride));
            }
            if mapping_failed || source_planes.len() != plane_count {
                user_data
                    .stats
                    .frame_copy_failures
                    .fetch_add(1, Ordering::Relaxed);
            } else if !source_planes.is_empty() {
                let sequence = user_data.stats.sequence.fetch_add(1, Ordering::Relaxed);
                match copy_pipewire_video_frame(
                    sequence,
                    timestamp_ns,
                    user_data.negotiated_format.format(),
                    size.width,
                    size.height,
                    &source_planes,
                ) {
                    Ok(frame) => {
                        let copied_bytes = frame.cpu_bytes().map_or(0, |bytes| bytes.len());
                        user_data
                            .stats
                            .cpu_copy_bytes
                            .fetch_add(copied_bytes as u64, Ordering::Relaxed);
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
        .map_err(|error| format!("could not register PipeWire video callbacks: {error}"))?;

    let format_bytes = packed_video_format_pod_bytes()?;
    let format = spa::pod::Pod::from_bytes(&format_bytes)
        .ok_or_else(|| "could not build the PipeWire video format parameter".to_owned())?;
    let mut params = [format];
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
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
        return Err(if stats.stream_failed.load(Ordering::Acquire) {
            "PipeWire video stream failed before becoming active".into()
        } else {
            "PipeWire video stream did not become active within 5 seconds".into()
        });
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
            return Err("PipeWire main loop failed during video capture".into());
        }
        if stats.stream_failed.load(Ordering::Acquire) {
            drop(listener);
            drop(stream);
            return Err("PipeWire video stream entered an error state".into());
        }
    }

    drop(listener);
    drop(stream);
    let queue = frames.metrics();
    let unknown = stats.unknown_buffers.load(Ordering::Relaxed);
    let metrics = LinuxPipeWireVideoCaptureMetrics {
        stream_node_id,
        frames_received: stats.frames_received.load(Ordering::Relaxed),
        payload_bytes_received: stats.payload_bytes_received.load(Ordering::Relaxed),
        cpu_copy_bytes: stats.cpu_copy_bytes.load(Ordering::Relaxed),
        cpu_frames_copied: stats.cpu_frames_copied.load(Ordering::Relaxed),
        frame_copy_failures: stats.frame_copy_failures.load(Ordering::Relaxed),
        malformed_buffers: stats.malformed_buffers.load(Ordering::Relaxed),
        queue_dropped_oldest: queue.dropped_oldest,
        timestamp_metadata_buffers: stats.timestamp_metadata_buffers.load(Ordering::Relaxed),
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
        return Err("PipeWire video stream was active but delivered no frames".into());
    }
    let mut captured_frames = Vec::with_capacity(queue.queued);
    while let Some(frame) = frames.try_pop() {
        captured_frames.push(frame);
    }
    Ok(LinuxPipeWireVideoCaptureResult {
        metrics,
        frames: captured_frames,
    })
}

fn packed_video_format_pod_bytes() -> Result<Vec<u8>, String> {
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
            spa::param::video::VideoFormat::NV12,
            spa::param::video::VideoFormat::P010_10LE,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRA,
            spa::param::video::VideoFormat::RGBx,
            spa::param::video::VideoFormat::RGBA,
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
                width: 8192,
                height: 8192
            }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 1, denom: 1 },
            spa::utils::Fraction { num: 120, denom: 1 }
        ),
    );
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map(|serialized| serialized.0.into_inner())
    .map_err(|error| format!("could not serialize PipeWire packed video format: {error}"))
}
