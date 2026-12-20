//! V4L2 camera streaming for single-planar and multi-planar capture queues.
//!
//! V4L2 MMAP buffers remain leased from the driver until the last native frame
//! reference drops. DMA-BUF export/import and a GPU path are separate gates.

use std::{
    cell::UnsafeCell,
    fs, io, mem,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_queue::ArrayQueue;

mod conversion;
use conversion::{RawFrameConversion, capture_video_format};

use superiorteams_media_core::{
    clock::TimestampClockDomain,
    frame::{
        ColorPrimaries, ColorRange, Colorimetry, FrameRotation, FrameTransform, MatrixCoefficients,
        NativeFrameResource, NativeResourceKind, PixelFormat, TransferFunction, VideoFormat,
        VideoFrame, VideoFrameError, VideoFrameMetadata, VideoPlaneLayout,
    },
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};
use v4l::{
    Device,
    buffer::{Flags as BufferFlags, Type},
    capability::Flags as DeviceFlags,
    format::{Format, FourCC},
    frameinterval::FrameIntervalEnum,
    framesize::FrameSizeEnum,
    memory::Memory,
    v4l_sys::{
        V4L2_CID_HFLIP, V4L2_CID_ROTATE, v4l2_buffer, v4l2_buffer__bindgen_ty_1, v4l2_exportbuffer,
        v4l2_fmtdesc, v4l2_format, v4l2_format__bindgen_ty_1, v4l2_plane, v4l2_plane__bindgen_ty_1,
        v4l2_requestbuffers, v4l2_streamparm, v4l2_streamparm__bindgen_ty_1,
    },
    v4l2,
    video::Capture as _,
    video::capture::Parameters as CaptureParameters,
};

const MMAP_BUFFER_COUNT: u32 = 8;
const DEQUEUE_TIMEOUT: Duration = Duration::from_millis(500);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const DISCONNECT_RECOVERY_ATTEMPTS: u32 = 15;
const DISCONNECT_RECOVERY_BASE_DELAY: Duration = Duration::from_millis(250);
const FORMAT_PREFERENCE: [[u8; 4]; 22] = [
    *b"NV12", *b"P010", *b"YUYV", *b"YU12", *b"YV12", *b"NV21", *b"UYVY", *b"YVYU", *b"VYUY",
    *b"RGB3", *b"BGR3", *b"AR24", *b"XR24", *b"AB24", *b"XB24", *b"RA24", *b"RX24", *b"BA24",
    *b"BX24", *b"BGR4", *b"RGB4", *b"GREY",
];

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

fn is_device_disconnected_io_error(error: &io::Error) -> bool {
    classify_linux_v4l2_failure(error.kind(), error.raw_os_error())
        == LinuxV4l2FailureClass::Disconnected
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

/// Translate V4L2's resolved color fields into the engine's explicit color
/// metadata. Unsupported or vendor-specific encodings remain `Unknown`.
pub fn linux_v4l2_colorimetry(
    colorspace: u32,
    ycbcr_encoding: u32,
    quantization: u32,
    transfer_function: u32,
) -> Colorimetry {
    let primaries = match colorspace {
        1 => ColorPrimaries::Bt601,
        3 => ColorPrimaries::Bt709,
        5 => ColorPrimaries::SmpteC,
        6 => ColorPrimaries::Ebu3213,
        7 | 8 => ColorPrimaries::Bt709,
        10 => ColorPrimaries::Bt2020,
        12 => ColorPrimaries::DciP3,
        _ => ColorPrimaries::Unknown,
    };
    let transfer = match transfer_function {
        0 => match colorspace {
            1 | 3 | 5 | 6 | 10 => TransferFunction::Bt709,
            2 => TransferFunction::Smpte240M,
            7 | 8 => TransferFunction::Srgb,
            11 => TransferFunction::Linear,
            12 => TransferFunction::Smpte428,
            _ => TransferFunction::Unknown,
        },
        1 => TransferFunction::Bt709,
        2 => TransferFunction::Srgb,
        4 => TransferFunction::Smpte240M,
        5 => TransferFunction::Linear,
        6 => TransferFunction::Smpte428,
        7 => TransferFunction::Pq,
        _ => TransferFunction::Unknown,
    };
    let matrix = match ycbcr_encoding {
        0 => match colorspace {
            3 | 12 => MatrixCoefficients::Bt709,
            10 => MatrixCoefficients::Bt2020,
            2 => MatrixCoefficients::Unknown,
            _ => MatrixCoefficients::Bt601,
        },
        1 | 5 => MatrixCoefficients::Bt601,
        2 => MatrixCoefficients::Bt709,
        6 => MatrixCoefficients::Bt2020,
        _ => MatrixCoefficients::Unknown,
    };
    let range = match quantization {
        1 => ColorRange::Full,
        2 => ColorRange::Limited,
        0 if colorspace == 7 => ColorRange::Full,
        0 => ColorRange::Limited,
        _ => ColorRange::Unknown,
    };
    Colorimetry {
        primaries,
        transfer,
        matrix,
        range,
    }
}

/// Non-streaming inventory result for one V4L2 video-capture node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxCameraDeviceInfo {
    /// Stable `/dev/v4l/by-id` or sysfs device/index identity when available.
    pub stable_id: Option<String>,
    pub path: PathBuf,
    pub label: Option<String>,
    pub driver: Option<String>,
    pub bus_info: Option<String>,
    pub access: LinuxCameraDeviceAccess,
    pub single_planar_capture: bool,
    pub multi_planar_capture: bool,
    pub streaming_io: bool,
    pub formats: Vec<String>,
    pub formats_error: Option<String>,
    /// Advertised raw/compressed pixel formats with discrete sizes and frame
    /// intervals where the driver reports them. Entries retain stepwise ranges.
    pub supported_modes: Vec<String>,
    pub supported_modes_error: Option<String>,
}

/// Requested single-planar V4L2 capture mode. The driver may negotiate a
/// nearby supported size or frame rate; inspect `LinuxV4l2Capture::mode()` for
/// the actual result. The original device mode is restored when the session's
/// final MMAP frame lease is released.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LinuxV4l2CaptureModeRequest {
    pub width: u32,
    pub height: u32,
    pub pixel_format: [u8; 4],
    /// Frames per second as a rational, e.g. 30/1. This is the inverse of
    /// V4L2's time-per-frame fraction reported by `LinuxV4l2NegotiatedMode`.
    pub frame_rate_numerator: u32,
    pub frame_rate_denominator: u32,
}

/// Actual single-planar V4L2 mode accepted by the driver. Frame interval uses
/// V4L2's seconds-per-frame fraction; `None` means the driver did not expose it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LinuxV4l2NegotiatedMode {
    pub width: u32,
    pub height: u32,
    pub pixel_format: [u8; 4],
    pub frame_interval_numerator: Option<u32>,
    pub frame_interval_denominator: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinuxCameraDeviceAccess {
    Available,
    PermissionDenied(String),
    Busy(String),
    Disconnected(String),
    Unsupported(String),
    Failed(String),
}

/// Enumerates V4L2 capture nodes without starting streams or changing device
/// state. Inaccessible nodes remain in the result with their failure category.
pub fn discover_v4l2_cameras() -> io::Result<Vec<LinuxCameraDeviceInfo>> {
    let mut devices = Vec::new();
    for path in v4l2_video_paths()? {
        let stable_id = stable_v4l2_id(&path);
        let fallback_label = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let device = match Device::with_path(&path) {
            Ok(device) => device,
            Err(error) => {
                devices.push(LinuxCameraDeviceInfo {
                    stable_id,
                    path,
                    label: fallback_label,
                    driver: None,
                    bus_info: None,
                    access: classify_inventory_io_error(error),
                    single_planar_capture: false,
                    multi_planar_capture: false,
                    streaming_io: false,
                    formats: Vec::new(),
                    formats_error: None,
                    supported_modes: Vec::new(),
                    supported_modes_error: None,
                });
                continue;
            }
        };
        let capabilities = match device.query_caps() {
            Ok(capabilities) => capabilities,
            Err(error) => {
                devices.push(LinuxCameraDeviceInfo {
                    stable_id,
                    path,
                    label: fallback_label,
                    driver: None,
                    bus_info: None,
                    access: classify_inventory_io_error(error),
                    single_planar_capture: false,
                    multi_planar_capture: false,
                    streaming_io: false,
                    formats: Vec::new(),
                    formats_error: None,
                    supported_modes: Vec::new(),
                    supported_modes_error: None,
                });
                continue;
            }
        };
        let single_planar_capture = capabilities
            .capabilities
            .contains(DeviceFlags::VIDEO_CAPTURE);
        let multi_planar_capture = capabilities
            .capabilities
            .contains(DeviceFlags::VIDEO_CAPTURE_MPLANE);
        if !single_planar_capture && !multi_planar_capture {
            continue;
        }
        let (formats, formats_error) = match device.enum_formats() {
            Ok(formats) => (
                formats
                    .into_iter()
                    .map(|format| format!("{} ({})", format.description, format.fourcc))
                    .collect(),
                None,
            ),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let (supported_modes, supported_modes_error) =
            enumerate_supported_modes(&device, &capabilities.card);
        devices.push(LinuxCameraDeviceInfo {
            stable_id,
            path,
            label: Some(capabilities.card),
            driver: Some(capabilities.driver),
            bus_info: Some(capabilities.bus),
            access: LinuxCameraDeviceAccess::Available,
            single_planar_capture,
            multi_planar_capture,
            streaming_io: capabilities.capabilities.contains(DeviceFlags::STREAMING),
            formats,
            formats_error,
            supported_modes,
            supported_modes_error,
        });
    }
    Ok(devices)
}

fn enumerate_supported_modes(device: &Device, label: &str) -> (Vec<String>, Option<String>) {
    let formats = match device.enum_formats() {
        Ok(formats) => formats,
        Err(error) => return (Vec::new(), Some(error.to_string())),
    };
    let mut modes = Vec::new();
    let mut failures = Vec::new();
    for format in formats {
        let sizes = match device.enum_framesizes(format.fourcc) {
            Ok(sizes) => sizes,
            Err(error) => {
                failures.push(format!("{} sizes: {error}", format.fourcc));
                continue;
            }
        };
        for size in sizes {
            match size.size {
                FrameSizeEnum::Discrete(discrete) => {
                    let resolution = format!("{}x{}", discrete.width, discrete.height);
                    match device.enum_frameintervals(format.fourcc, discrete.width, discrete.height)
                    {
                        Ok(intervals) if !intervals.is_empty() => {
                            for interval in intervals {
                                let detail = match interval.interval {
                                    FrameIntervalEnum::Discrete(interval) => format!(
                                        "{} {resolution} interval={}/{}s",
                                        format.fourcc, interval.numerator, interval.denominator
                                    ),
                                    FrameIntervalEnum::Stepwise(interval) => format!(
                                        "{} {resolution} interval={}/{}..{}/{}s step={}/{}s",
                                        format.fourcc,
                                        interval.min.numerator,
                                        interval.min.denominator,
                                        interval.max.numerator,
                                        interval.max.denominator,
                                        interval.step.numerator,
                                        interval.step.denominator
                                    ),
                                };
                                modes.push(detail);
                            }
                        }
                        Ok(_) => modes.push(format!("{} {resolution}", format.fourcc)),
                        Err(error) => {
                            failures
                                .push(format!("{} {resolution} intervals: {error}", format.fourcc));
                            modes.push(format!("{} {resolution}", format.fourcc));
                        }
                    }
                }
                FrameSizeEnum::Stepwise(stepwise) => {
                    let size_range = format!(
                        "{} {}x{}..{}x{} step={}x{}",
                        format.fourcc,
                        stepwise.min_width,
                        stepwise.min_height,
                        stepwise.max_width,
                        stepwise.max_height,
                        stepwise.step_width,
                        stepwise.step_height
                    );
                    match device.enum_frameintervals(
                        format.fourcc,
                        stepwise.min_width,
                        stepwise.min_height,
                    ) {
                        Ok(intervals) if !intervals.is_empty() => {
                            for interval in intervals {
                                let detail = match interval.interval {
                                    FrameIntervalEnum::Discrete(interval) => format!(
                                        "{size_range} interval={}/{}s at minimum size",
                                        interval.numerator, interval.denominator
                                    ),
                                    FrameIntervalEnum::Stepwise(interval) => format!(
                                        "{size_range} interval={}/{}..{}/{}s step={}/{}s at minimum size",
                                        interval.min.numerator,
                                        interval.min.denominator,
                                        interval.max.numerator,
                                        interval.max.denominator,
                                        interval.step.numerator,
                                        interval.step.denominator
                                    ),
                                };
                                modes.push(detail);
                            }
                        }
                        Ok(_) => modes.push(format!("{size_range} (no frame interval reported)")),
                        Err(error) => {
                            failures.push(format!("{size_range} intervals: {error}"));
                            modes.push(size_range);
                        }
                    }
                }
            }
        }
    }
    let error = (!failures.is_empty()).then(|| format!("{label}: {}", failures.join("; ")));
    (modes, error)
}

fn stable_v4l2_id(path: &Path) -> Option<String> {
    let canonical_path = path.canonicalize().ok()?;
    if let Ok(aliases) = fs::read_dir("/dev/v4l/by-id") {
        for alias in aliases.filter_map(Result::ok) {
            if alias.path().canonicalize().ok().as_ref() == Some(&canonical_path)
                && let Some(name) = alias.file_name().to_str()
            {
                return Some(format!("v4l2:by-id:{name}"));
            }
        }
    }

    let node = path.file_name()?.to_str()?;
    let sysfs_node = Path::new("/sys/class/video4linux").join(node);
    let device = fs::canonicalize(sysfs_node.join("device")).ok()?;
    let index = fs::read_to_string(sysfs_node.join("index")).ok()?;
    Some(format!("v4l2:{}:{}", device.display(), index.trim()))
}

fn v4l2_video_paths() -> io::Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir("/dev")?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("video"))
                .is_some_and(|index| {
                    !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

fn select_v4l2_recovery_path(
    requested_path: &Path,
    expected_stable_id: Option<&str>,
    candidates: &[(PathBuf, Option<String>)],
) -> Option<PathBuf> {
    let Some(expected_stable_id) = expected_stable_id.filter(|id| !id.is_empty()) else {
        return Some(requested_path.to_path_buf());
    };
    candidates
        .iter()
        .find(|(_, candidate_id)| candidate_id.as_deref() == Some(expected_stable_id))
        .map(|(path, _)| path.clone())
}

fn resolve_v4l2_recovery_path(
    requested_path: &Path,
    expected_stable_id: Option<&str>,
) -> Result<PathBuf, LinuxV4l2CaptureError> {
    let Some(expected_stable_id) = expected_stable_id else {
        return Ok(requested_path.to_path_buf());
    };
    let paths = v4l2_video_paths()
        .map_err(|error| map_io_error("enumerate V4L2 devices during recovery", error))?;
    let candidates = paths
        .into_iter()
        .map(|path| {
            let stable_id = stable_v4l2_id(&path);
            (path, stable_id)
        })
        .collect::<Vec<_>>();
    select_v4l2_recovery_path(requested_path, Some(expected_stable_id), &candidates).ok_or_else(
        || LinuxV4l2CaptureError::DeviceOpen {
            path: requested_path.display().to_string(),
            class: LinuxV4l2FailureClass::Disconnected,
            reason: format!("device with stable identity {expected_stable_id} has not reappeared"),
        },
    )
}

fn classify_inventory_io_error(error: io::Error) -> LinuxCameraDeviceAccess {
    let detail = error.to_string();
    match classify_linux_v4l2_failure(error.kind(), error.raw_os_error()) {
        LinuxV4l2FailureClass::PermissionDenied => {
            LinuxCameraDeviceAccess::PermissionDenied(detail)
        }
        LinuxV4l2FailureClass::Busy => LinuxCameraDeviceAccess::Busy(detail),
        LinuxV4l2FailureClass::Disconnected => LinuxCameraDeviceAccess::Disconnected(detail),
        LinuxV4l2FailureClass::Unsupported => LinuxCameraDeviceAccess::Unsupported(detail),
        LinuxV4l2FailureClass::Other => LinuxCameraDeviceAccess::Failed(detail),
    }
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

/// Convert a multi-planar V4L2 format into logical video planes. `NM12` is
/// V4L2's two-memory-plane NV12 variant; standard `NV12`/`P010` may be either
/// one contiguous memory plane or separate luma/chroma memory planes.
pub fn linux_v4l2_multiplanar_video_format(
    fourcc: [u8; 4],
    width: u32,
    height: u32,
    bytes_per_line: &[u32],
    memory_plane_count: usize,
) -> Result<VideoFormat, LinuxV4l2CaptureError> {
    if memory_plane_count == 0
        || memory_plane_count > 8
        || bytes_per_line.len() < memory_plane_count
    {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "multi-planar pixel format",
            reason: format!(
                "invalid memory-plane count {memory_plane_count} for {} stride value(s)",
                bytes_per_line.len()
            ),
        });
    }
    let normalized_fourcc = if fourcc == *b"NM12" { *b"NV12" } else { fourcc };
    let mut format = linux_v4l2_video_format(normalized_fourcc, width, height, bytes_per_line[0])?;
    let logical_plane_count = format.planes.len();
    if memory_plane_count != 1 && memory_plane_count != logical_plane_count {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "multi-planar pixel format",
            reason: format!(
                "{} logical plane(s) cannot be represented by {memory_plane_count} memory plane(s)",
                logical_plane_count
            ),
        });
    }
    if fourcc == *b"NM12" && memory_plane_count != 2 {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "NV12M memory layout",
            reason: format!("NV12M requires two memory planes, got {memory_plane_count}"),
        });
    }

    if memory_plane_count == logical_plane_count && memory_plane_count > 1 {
        let width =
            usize::try_from(width).map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        for (index, plane) in format.planes.iter_mut().enumerate() {
            let minimum_stride = match format.pixel_format {
                PixelFormat::Nv12 | PixelFormat::Gray8 => width,
                PixelFormat::Yuyv | PixelFormat::P010 => width
                    .checked_mul(2)
                    .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?,
                PixelFormat::Bgra8 | PixelFormat::Rgba8 => width
                    .checked_mul(4)
                    .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?,
                PixelFormat::Rgba16Float => width
                    .checked_mul(8)
                    .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?,
            };
            let reported_stride = usize::try_from(bytes_per_line[index])
                .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
            if reported_stride != 0 && reported_stride < minimum_stride {
                return Err(LinuxV4l2CaptureError::InvalidFrameFormat(
                    VideoFrameError::RowStrideTooSmall {
                        index,
                        actual: reported_stride,
                        minimum: minimum_stride,
                    },
                ));
            }
            plane.row_stride = if reported_stride == 0 {
                minimum_stride
            } else {
                reported_stride
            };
            plane.offset = None;
        }
    }
    format
        .validate(None)
        .map_err(LinuxV4l2CaptureError::InvalidFrameFormat)?;
    Ok(format)
}

fn capture_colorimetry(device: &Device) -> Result<Colorimetry, LinuxV4l2CaptureError> {
    let mut raw = v4l2_format {
        type_: Type::VideoCapture as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: raw requests the active single-planar VIDEO_CAPTURE format.
    unsafe {
        v4l2::ioctl(
            device.handle().fd(),
            v4l2::vidioc::VIDIOC_G_FMT,
            &mut raw as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("capture colorimetry query", error))?;
    // SAFETY: G_FMT was called with VIDEO_CAPTURE, so the driver filled `pix`.
    let pixel = unsafe { raw.fmt.pix };
    // SAFETY: supported capture formats are YUV/greyscale, so this union member
    // is the V4L2 YCbCr encoding value rather than HSV encoding.
    let ycbcr_encoding = unsafe { pixel.__bindgen_anon_1.ycbcr_enc };
    Ok(linux_v4l2_colorimetry(
        pixel.colorspace,
        ycbcr_encoding,
        pixel.quantization,
        pixel.xfer_func,
    ))
}

fn mplane_frame_interval(params: &v4l2_streamparm) -> Option<(u32, u32)> {
    // SAFETY: callers only pass VIDEO_CAPTURE_MPLANE parameters.
    let capture = unsafe { params.parm.capture };
    let interval = capture.timeperframe;
    (interval.numerator > 0 && interval.denominator > 0)
        .then_some((interval.numerator, interval.denominator))
}

fn query_mplane_format(fd: i32) -> Result<v4l2_format, LinuxV4l2CaptureError> {
    let mut format = v4l2_format {
        type_: Type::VideoCaptureMplane as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: the union type selects the multi-planar capture format.
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_G_FMT,
            &mut format as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar format query", error))?;
    Ok(format)
}

fn query_mplane_params(fd: i32) -> Result<v4l2_streamparm, LinuxV4l2CaptureError> {
    let mut params = v4l2_streamparm {
        type_: Type::VideoCaptureMplane as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: the union type selects multi-planar capture parameters.
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_G_PARM,
            &mut params as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar frame interval query", error))?;
    Ok(params)
}

fn mplane_format_details(
    format: &v4l2_format,
) -> Result<(u32, u32, [u8; 4], Vec<u32>), LinuxV4l2CaptureError> {
    // SAFETY: `format.type_` is VIDEO_CAPTURE_MPLANE.
    let pixel = unsafe { format.fmt.pix_mp };
    let width = pixel.width;
    let height = pixel.height;
    let fourcc = pixel.pixelformat.to_ne_bytes();
    let plane_count = pixel.num_planes as usize;
    if plane_count == 0 || plane_count > 8 {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "multi-planar format negotiation",
            reason: format!("driver reported invalid plane count {plane_count}"),
        });
    }
    // The packed plane-format array has alignment 1. Read it without creating
    // references to potentially unaligned fields in the enclosing packed struct.
    let plane_formats = unsafe { std::ptr::addr_of!(pixel.plane_fmt).read_unaligned() };
    let strides = plane_formats[..plane_count]
        .iter()
        .map(|plane| plane.bytesperline)
        .collect();
    Ok((width, height, fourcc, strides))
}

fn mplane_colorimetry(format: &v4l2_format) -> Colorimetry {
    // SAFETY: `format.type_` is VIDEO_CAPTURE_MPLANE and this engine accepts
    // only YUV/greyscale formats, so the union's YCbCr member is active.
    let pixel = unsafe { format.fmt.pix_mp };
    // SAFETY: YCbCr encoding is the active member for the supported formats.
    let ycbcr_encoding = unsafe { pixel.__bindgen_anon_1.ycbcr_enc } as u32;
    linux_v4l2_colorimetry(
        pixel.colorspace,
        ycbcr_encoding,
        pixel.quantization as u32,
        pixel.xfer_func as u32,
    )
}

fn mplane_video_format(format: &v4l2_format) -> Result<VideoFormat, LinuxV4l2CaptureError> {
    let (width, height, fourcc, strides) = mplane_format_details(format)?;
    let mut video_format =
        linux_v4l2_multiplanar_video_format(fourcc, width, height, &strides, strides.len())?;
    video_format.colorimetry = mplane_colorimetry(format);
    Ok(video_format)
}

fn mplane_negotiated_mode(
    format: &v4l2_format,
    params: Option<&v4l2_streamparm>,
) -> Result<LinuxV4l2NegotiatedMode, LinuxV4l2CaptureError> {
    let (width, height, pixel_format, _) = mplane_format_details(format)?;
    let interval = params.and_then(mplane_frame_interval);
    Ok(LinuxV4l2NegotiatedMode {
        width,
        height,
        pixel_format,
        frame_interval_numerator: interval.map(|interval| interval.0),
        frame_interval_denominator: interval.map(|interval| interval.1),
    })
}

fn enumerate_mplane_fourccs(fd: i32) -> Result<Vec<[u8; 4]>, LinuxV4l2CaptureError> {
    let mut formats = Vec::new();
    for index in 0..256_u32 {
        let mut description = v4l2_fmtdesc {
            index,
            type_: Type::VideoCaptureMplane as u32,
            ..unsafe { mem::zeroed() }
        };
        // SAFETY: description is initialized for QUERYBUF's negotiated type.
        match unsafe {
            v4l2::ioctl(
                fd,
                v4l2::vidioc::VIDIOC_ENUM_FMT,
                &mut description as *mut _ as *mut std::ffi::c_void,
            )
        } {
            Ok(()) => formats.push(description.pixelformat.to_ne_bytes()),
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) => break,
            Err(error) => return Err(map_io_error("multi-planar format enumeration", error)),
        }
    }
    Ok(formats)
}

static NV12_MPLANE_FOURCCS: [[u8; 4]; 2] = [*b"NM12", *b"NV12"];
static P010_MPLANE_FOURCCS: [[u8; 4]; 1] = [*b"P010"];
static YUYV_MPLANE_FOURCCS: [[u8; 4]; 1] = [*b"YUYV"];
static GREY_MPLANE_FOURCCS: [[u8; 4]; 1] = [*b"GREY"];

fn mplane_fourcc_candidates(logical_fourcc: [u8; 4]) -> &'static [[u8; 4]] {
    match logical_fourcc {
        [b'N', b'V', b'1', b'2'] => &NV12_MPLANE_FOURCCS,
        [b'P', b'0', b'1', b'0'] => &P010_MPLANE_FOURCCS,
        [b'Y', b'U', b'Y', b'V'] => &YUYV_MPLANE_FOURCCS,
        [b'G', b'R', b'E', b'Y'] => &GREY_MPLANE_FOURCCS,
        _ => &[],
    }
}

fn choose_mplane_fourcc(fd: i32, preferred: [u8; 4]) -> Result<[u8; 4], LinuxV4l2CaptureError> {
    let supported = enumerate_mplane_fourccs(fd)?;
    for logical in std::iter::once(preferred).chain(FORMAT_PREFERENCE) {
        if let Some(candidate) = mplane_fourcc_candidates(logical)
            .iter()
            .find(|candidate| supported.contains(candidate))
        {
            return Ok(*candidate);
        }
    }
    Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(
        "no supported raw multi-planar format".into(),
    ))
}

fn set_mplane_format(
    fd: i32,
    width: u32,
    height: u32,
    fourcc: [u8; 4],
) -> Result<v4l2_format, LinuxV4l2CaptureError> {
    let mut pixel = unsafe { mem::zeroed::<v4l::v4l_sys::v4l2_pix_format_mplane>() };
    pixel.width = width;
    pixel.height = height;
    pixel.pixelformat = u32::from_ne_bytes(fourcc);
    let mut format = v4l2_format {
        type_: Type::VideoCaptureMplane as u32,
        fmt: v4l2_format__bindgen_ty_1 { pix_mp: pixel },
    };
    // SAFETY: `format` selects VIDEO_CAPTURE_MPLANE and a supported FourCC.
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_S_FMT,
            &mut format as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar format negotiation", error))?;
    Ok(format)
}

fn set_mplane_frame_rate(
    fd: i32,
    rate_numerator: u32,
    rate_denominator: u32,
) -> Result<v4l2_streamparm, LinuxV4l2CaptureError> {
    let mut params = query_mplane_params(fd)?;
    // SAFETY: params selects VIDEO_CAPTURE_MPLANE's capture parameter union.
    let mut capture = unsafe { params.parm.capture };
    capture.timeperframe.numerator = rate_denominator;
    capture.timeperframe.denominator = rate_numerator;
    params.parm = v4l2_streamparm__bindgen_ty_1 { capture };
    // SAFETY: params remains tagged as VIDEO_CAPTURE_MPLANE.
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_S_PARM,
            &mut params as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar frame rate negotiation", error))?;
    Ok(params)
}

fn v4l2_frame_transform(
    rotation_degrees: Option<i64>,
    mirrored: Option<bool>,
) -> Option<FrameTransform> {
    let rotation = match rotation_degrees? {
        0 => FrameRotation::Degrees0,
        90 => FrameRotation::Degrees90,
        180 => FrameRotation::Degrees180,
        270 => FrameRotation::Degrees270,
        _ => return None,
    };
    Some(FrameTransform {
        rotation,
        mirrored: mirrored?,
    })
}

fn query_frame_transform(device: &Device) -> Option<FrameTransform> {
    let rotation = match device.control(V4L2_CID_ROTATE).ok()?.value {
        v4l::control::Value::Integer(value) => Some(value),
        _ => None,
    };
    let mirrored = match device.control(V4L2_CID_HFLIP).ok()?.value {
        v4l::control::Value::Boolean(value) => Some(value),
        v4l::control::Value::Integer(value) => Some(value != 0),
        _ => None,
    };
    v4l2_frame_transform(rotation, mirrored)
}

fn is_supported_fourcc(fourcc: [u8; 4]) -> bool {
    FORMAT_PREFERENCE.contains(&fourcc)
}

fn validate_mode_request(
    request: LinuxV4l2CaptureModeRequest,
) -> Result<(), LinuxV4l2CaptureError> {
    if request.width == 0
        || request.height == 0
        || request.frame_rate_numerator == 0
        || request.frame_rate_denominator == 0
    {
        return Err(LinuxV4l2CaptureError::InvalidModeRequest);
    }
    if !is_supported_fourcc(request.pixel_format) {
        return Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(
            fourcc_string(request.pixel_format),
        ));
    }
    capture_video_format(request.pixel_format, request.width, request.height, 0)?;
    Ok(())
}

fn negotiated_v4l2_mode(
    format: Format,
    params: Option<CaptureParameters>,
) -> LinuxV4l2NegotiatedMode {
    let interval = params
        .map(|params| params.interval)
        .filter(|interval| interval.numerator > 0 && interval.denominator > 0);
    LinuxV4l2NegotiatedMode {
        width: format.width,
        height: format.height,
        pixel_format: format.fourcc.repr,
        frame_interval_numerator: interval.map(|interval| interval.numerator),
        frame_interval_denominator: interval.map(|interval| interval.denominator),
    }
}

fn fourcc_string(fourcc: [u8; 4]) -> String {
    String::from_utf8_lossy(&fourcc).into_owned()
}

/// Active V4L2 capture. Frames retain their dequeued MMAP buffer until the
/// final `VideoFrame` lease is released. Additional raw camera layouts are
/// normalized into immutable owned CPU frames before the driver buffer is requeued.
pub struct LinuxV4l2Capture {
    path: PathBuf,
    format: VideoFormat,
    mode: LinuxV4l2NegotiatedMode,
    frames: Arc<VideoFrameQueue>,
    metrics: Arc<CaptureStats>,
    mode_restore: Arc<ModeRestoreTracker>,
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
        Self::start_internal(path.as_ref(), queue_capacity, None)
    }

    /// Start capture after requesting a resolution, raw pixel format, and
    /// frame rate. The negotiated mode is reported by `mode()`.
    pub fn start_with_mode(
        path: impl AsRef<Path>,
        queue_capacity: usize,
        requested_mode: LinuxV4l2CaptureModeRequest,
    ) -> Result<Self, LinuxV4l2CaptureError> {
        validate_mode_request(requested_mode)?;
        Self::start_internal(path.as_ref(), queue_capacity, Some(requested_mode))
    }

    fn start_internal(
        requested_path: &Path,
        queue_capacity: usize,
        requested_mode: Option<LinuxV4l2CaptureModeRequest>,
    ) -> Result<Self, LinuxV4l2CaptureError> {
        let path = requested_path.to_path_buf();
        let frames =
            Arc::new(VideoFrameQueue::new(queue_capacity).map_err(LinuxV4l2CaptureError::Queue)?);
        let metrics = Arc::new(CaptureStats::default());
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let (stop_sender, stop_receiver) = mpsc::sync_channel(1);
        let worker_frames = Arc::clone(&frames);
        let worker_metrics = Arc::clone(&metrics);
        let mode_restore = Arc::new(ModeRestoreTracker::default());
        mode_restore.complete(Ok(()));
        let worker_mode_restore = Arc::clone(&mode_restore);
        let worker_path = path.clone();
        let worker_stable_id = stable_v4l2_id(&path);
        let worker = thread::Builder::new()
            .name("superiorteams-v4l2-camera".to_owned())
            .spawn(move || {
                let control = V4l2CaptureWorkerControl {
                    stop_receiver,
                    ready_sender,
                    requested_mode,
                    mode_restore: worker_mode_restore,
                    stored_identity: Mutex::new(None),
                    stable_id: worker_stable_id,
                    started_once: std::sync::atomic::AtomicBool::new(false),
                    fault_injection: V4l2TestFaultInjection::from_environment(),
                };
                let mut consecutive_recovery_attempts = 0_u32;
                loop {
                    let successful_recoveries_before =
                        worker_metrics.successful_recoveries.load(Ordering::Relaxed);
                    let result = if control.started_once.load(Ordering::Acquire) {
                        resolve_v4l2_recovery_path(&worker_path, control.stable_id.as_deref())
                            .and_then(|attempt_path| {
                                if attempt_path != worker_path {
                                    worker_metrics
                                        .recovery_path_redirects
                                        .fetch_add(1, Ordering::Relaxed);
                                }
                                capture_worker(
                                    attempt_path,
                                    Arc::clone(&worker_frames),
                                    Arc::clone(&worker_metrics),
                                    control.requested_mode,
                                    &control,
                                )
                            })
                    } else {
                        capture_worker(
                            worker_path.clone(),
                            Arc::clone(&worker_frames),
                            Arc::clone(&worker_metrics),
                            control.requested_mode,
                            &control,
                        )
                    };
                    let successful_recoveries_after =
                        worker_metrics.successful_recoveries.load(Ordering::Relaxed);
                    if successful_recoveries_after > successful_recoveries_before {
                        consecutive_recovery_attempts = 0;
                    }
                    let Err(error) = result else {
                        return Ok(());
                    };

                    let attempts = worker_metrics.recovery_attempts.load(Ordering::Relaxed);
                    let completed_attempts = worker_metrics
                        .successful_recoveries
                        .load(Ordering::Relaxed)
                        .saturating_add(worker_metrics.recovery_failures.load(Ordering::Relaxed));
                    if attempts > completed_attempts {
                        worker_metrics
                            .recovery_failures
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    if !control.started_once.load(Ordering::Acquire)
                        || !is_disconnect_recovery_error(&error)
                        || consecutive_recovery_attempts >= DISCONNECT_RECOVERY_ATTEMPTS
                    {
                        return Err(error);
                    }

                    while worker_frames.try_pop().is_some() {
                        worker_metrics
                            .recovery_stale_frames_flushed
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    control.mode_restore.wait(Duration::from_secs(3))?;
                    worker_metrics
                        .recovery_attempts
                        .fetch_add(1, Ordering::Relaxed);
                    let delay = disconnect_recovery_delay(consecutive_recovery_attempts);
                    consecutive_recovery_attempts += 1;
                    match control.stop_receiver.recv_timeout(delay) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            })
            .map_err(|error| LinuxV4l2CaptureError::WorkerStart(error.to_string()))?;

        match ready_receiver.recv_timeout(STARTUP_TIMEOUT) {
            Ok(Ok((format, mode))) => Ok(Self {
                path,
                format,
                mode,
                frames,
                metrics,
                mode_restore,
                stop_sender: Some(stop_sender),
                worker: Some(worker),
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                match mode_restore.wait(Duration::from_secs(3)) {
                    Ok(()) => Err(error),
                    Err(restore_error) => Err(restore_error),
                }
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

    /// Frame layout delivered to consumers after any packing conversion.
    /// `mode()` reports the original camera FourCC instead.
    pub fn format(&self) -> &VideoFormat {
        &self.format
    }

    /// The actual format, resolution, and frame interval selected by V4L2.
    pub fn mode(&self) -> LinuxV4l2NegotiatedMode {
        self.mode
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
            recovery_attempts: self.metrics.recovery_attempts.load(Ordering::Relaxed),
            successful_recoveries: self.metrics.successful_recoveries.load(Ordering::Relaxed),
            recovery_failures: self.metrics.recovery_failures.load(Ordering::Relaxed),
            recovery_path_redirects: self.metrics.recovery_path_redirects.load(Ordering::Relaxed),
            recovery_stale_frames_flushed: self
                .metrics
                .recovery_stale_frames_flushed
                .load(Ordering::Relaxed),
            queue: self.frames.metrics(),
        }
    }

    /// Stop the device stream and join its capture worker. Calling it more
    /// than once is safe.
    pub fn stop(&mut self) -> Result<(), LinuxV4l2CaptureError> {
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }
        let worker_result = match self.worker.take() {
            Some(worker) => worker
                .join()
                .map_err(|_| LinuxV4l2CaptureError::WorkerPanicked)?,
            None => Ok(()),
        };
        while self.frames.try_pop().is_some() {}
        self.mode_restore.wait(Duration::from_secs(3))?;
        worker_result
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
    /// includes packing conversion. Direct native layouts keep it at zero.
    pub owned_cpu_copy_bytes: u64,
    pub driver_monotonic_timestamps: u64,
    pub fallback_timestamps: u64,
    /// Frames backed by retained V4L2 MMAP buffers; this does not prove that
    /// the kernel or device performed no internal transfer.
    pub native_frames: u64,
    /// CPU-addressable bytes exposed through native MMAP leases without import.
    pub cpu_mapped_frames: u64,
    pub cpu_mapped_bytes: u64,
    /// Total number of native-frame leases acquired for V4L2 buffers.
    pub native_buffers_held: u64,
    /// Leases returned and requeued while STREAMON is active. Leases dropped
    /// after STREAMOFF are destroyed with the MMAP pool instead of being
    /// requeued, so they do not increment this counter.
    pub native_buffers_released: u64,
    pub mmap_buffer_count: usize,
    pub dmabuf_exported_buffers: u64,
    /// Number of bounded reopen attempts after an active stream disconnects.
    pub recovery_attempts: u64,
    /// Number of reopened streams that reached STREAMON for the same device identity.
    pub successful_recoveries: u64,
    /// Reopen attempts that failed before the bounded retry budget ended.
    pub recovery_failures: u64,
    /// Reopen attempts redirected to a new `/dev/videoN` node matching the
    /// original stable V4L2 identity.
    pub recovery_path_redirects: u64,
    /// Queued frames discarded after disconnect so stale frames do not cross recovery.
    pub recovery_stale_frames_flushed: u64,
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
    recovery_attempts: AtomicU64,
    successful_recoveries: AtomicU64,
    recovery_failures: AtomicU64,
    recovery_path_redirects: AtomicU64,
    recovery_stale_frames_flushed: AtomicU64,
}

struct V4l2TestFaultInjection {
    #[cfg(feature = "test-fault-injection")]
    disconnect_after_frames: Option<u64>,
    #[cfg(feature = "test-fault-injection")]
    disconnect_injected: std::sync::atomic::AtomicBool,
}

impl V4l2TestFaultInjection {
    fn from_environment() -> Self {
        #[cfg(feature = "test-fault-injection")]
        {
            Self {
                disconnect_after_frames: std::env::var(
                    "SUPERIORTEAMS_V4L2_TEST_DISCONNECT_AFTER_FRAMES",
                )
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|frames| *frames > 0),
                disconnect_injected: std::sync::atomic::AtomicBool::new(false),
            }
        }
        #[cfg(not(feature = "test-fault-injection"))]
        {
            Self {}
        }
    }

    fn take_disconnect_fault(&self, frames_received: u64) -> bool {
        #[cfg(feature = "test-fault-injection")]
        {
            self.disconnect_after_frames
                .is_some_and(|after| frames_received >= after)
                && !self.disconnect_injected.swap(true, Ordering::AcqRel)
        }
        #[cfg(not(feature = "test-fault-injection"))]
        {
            let _ = frames_received;
            false
        }
    }
}

#[derive(Default)]
struct ModeRestoreTracker {
    result: Mutex<Option<Result<(), String>>>,
    changed: Condvar,
}

impl ModeRestoreTracker {
    fn reset(&self) {
        if let Ok(mut result) = self.result.lock() {
            *result = None;
        }
    }

    fn complete(&self, result: Result<(), String>) {
        if let Ok(mut state) = self.result.lock() {
            *state = Some(result);
            self.changed.notify_all();
        }
    }

    fn wait(&self, timeout: Duration) -> Result<(), LinuxV4l2CaptureError> {
        let state = self.result.lock().map_err(|_| {
            LinuxV4l2CaptureError::ModeRestore("restore status lock poisoned".into())
        })?;
        let (state, _) = self
            .changed
            .wait_timeout_while(state, timeout, |state| state.is_none())
            .map_err(|_| {
                LinuxV4l2CaptureError::ModeRestore("restore status lock poisoned".into())
            })?;
        match state.as_ref() {
            Some(Ok(())) => Ok(()),
            Some(Err(reason)) => Err(LinuxV4l2CaptureError::ModeRestore(reason.clone())),
            None => Err(LinuxV4l2CaptureError::ModeRestorePending),
        }
    }
}

struct V4l2ModeRestore {
    handle: Arc<v4l::device::Handle>,
    original_format: Format,
    original_params: Option<CaptureParameters>,
    restore_format: bool,
    restore_params: bool,
    tracker: Arc<ModeRestoreTracker>,
}

impl V4l2ModeRestore {
    fn new(
        handle: Arc<v4l::device::Handle>,
        original_format: Format,
        original_params: Option<CaptureParameters>,
        tracker: Arc<ModeRestoreTracker>,
    ) -> Self {
        Self {
            handle,
            original_format,
            original_params,
            restore_format: false,
            restore_params: false,
            tracker,
        }
    }

    fn mark_changed_mode(&mut self) -> Result<(), LinuxV4l2CaptureError> {
        if !self
            .original_params
            .is_some_and(|params| params.interval.numerator > 0 && params.interval.denominator > 0)
        {
            return Err(LinuxV4l2CaptureError::UnsupportedOperation {
                operation: "restore the previous V4L2 frame interval",
                reason:
                    "the device did not provide a valid capture interval before mode negotiation"
                        .into(),
            });
        }
        self.restore_format = true;
        self.restore_params = true;
        Ok(())
    }

    fn restore(&mut self) -> Result<(), String> {
        let mut failures = Vec::new();
        if self.restore_format {
            let mut raw = v4l2_format {
                type_: Type::VideoCapture as u32,
                fmt: v4l2_format__bindgen_ty_1 {
                    pix: self.original_format.into(),
                },
            };
            // SAFETY: raw contains a valid single-planar format snapshot for this device.
            match unsafe {
                v4l2::ioctl(
                    self.handle.fd(),
                    v4l2::vidioc::VIDIOC_S_FMT,
                    &mut raw as *mut _ as *mut std::ffi::c_void,
                )
            } {
                Err(error) if is_device_disconnected_io_error(&error) => return Ok(()),
                Err(error) => failures.push(format!("format restore failed: {error}")),
                Ok(()) => {
                    // SAFETY: S_FMT was called with VIDEO_CAPTURE, so the driver
                    // wrote the active single-planar `pix` union member.
                    let restored = unsafe { raw.fmt.pix };
                    let original = v4l::v4l_sys::v4l2_pix_format::from(self.original_format);
                    if restored.width != original.width
                        || restored.height != original.height
                        || restored.pixelformat != original.pixelformat
                        || restored.bytesperline != original.bytesperline
                    {
                        failures.push(format!(
                            "driver negotiated {}x{} {:?} stride {} instead of {}x{} {:?} stride {}",
                            restored.width,
                            restored.height,
                            String::from_utf8_lossy(&restored.pixelformat.to_ne_bytes()),
                            restored.bytesperline,
                            original.width,
                            original.height,
                            self.original_format.fourcc.repr,
                            original.bytesperline
                        ));
                    }
                }
            }
        }
        if self.restore_params
            && let Some(params) = self.original_params
        {
            let mut raw = v4l2_streamparm {
                type_: Type::VideoCapture as u32,
                parm: v4l2_streamparm__bindgen_ty_1 {
                    capture: params.into(),
                },
            };
            // SAFETY: raw contains the saved single-planar capture parameters.
            match unsafe {
                v4l2::ioctl(
                    self.handle.fd(),
                    v4l2::vidioc::VIDIOC_S_PARM,
                    &mut raw as *mut _ as *mut std::ffi::c_void,
                )
            } {
                Err(error) if is_device_disconnected_io_error(&error) => return Ok(()),
                Err(error) => failures.push(format!("frame interval restore failed: {error}")),
                Ok(()) => {
                    // SAFETY: S_PARM was called with VIDEO_CAPTURE, selecting
                    // the single-planar capture parameter union member.
                    let restored = unsafe { raw.parm.capture.timeperframe };
                    if restored.numerator != params.interval.numerator
                        || restored.denominator != params.interval.denominator
                    {
                        failures.push(format!(
                            "driver negotiated frame interval {}/{}s instead of {}/{}s",
                            restored.numerator,
                            restored.denominator,
                            params.interval.numerator,
                            params.interval.denominator
                        ));
                    }
                }
            }
        }
        self.restore_format = false;
        self.restore_params = false;
        match failures.is_empty() {
            true => Ok(()),
            false => Err(failures.join("; ")),
        }
    }
}

impl Drop for V4l2ModeRestore {
    fn drop(&mut self) {
        let tracker = Arc::clone(&self.tracker);
        tracker.complete(self.restore());
    }
}

struct V4l2MplaneModeRestore {
    handle: Arc<v4l::device::Handle>,
    original_format: v4l2_format,
    original_params: Option<v4l2_streamparm>,
    restore_format: bool,
    restore_params: bool,
    tracker: Arc<ModeRestoreTracker>,
}

// SAFETY: both ioctl snapshots are tagged multi-planar values with no live
// pointers. They are immutable after the worker transfers them to the pool;
// restoration mutates only a local copy while `Drop` has exclusive access.
// The device handle and tracker are themselves thread-safe.
unsafe impl Send for V4l2MplaneModeRestore {}
// SAFETY: shared access only observes the immutable snapshots and tracker;
// the only mutation happens through exclusive restoration during `Drop`.
unsafe impl Sync for V4l2MplaneModeRestore {}

impl V4l2MplaneModeRestore {
    fn new(
        handle: Arc<v4l::device::Handle>,
        original_format: v4l2_format,
        original_params: Option<v4l2_streamparm>,
        tracker: Arc<ModeRestoreTracker>,
    ) -> Self {
        Self {
            handle,
            original_format,
            original_params,
            restore_format: false,
            restore_params: false,
            tracker,
        }
    }

    fn mark_changed_mode(&mut self) -> Result<(), LinuxV4l2CaptureError> {
        if !self
            .original_params
            .as_ref()
            .and_then(mplane_frame_interval)
            .is_some()
        {
            return Err(LinuxV4l2CaptureError::UnsupportedOperation {
                operation: "restore the previous multi-planar V4L2 frame interval",
                reason:
                    "the device did not provide a valid capture interval before mode negotiation"
                        .into(),
            });
        }
        self.restore_format = true;
        self.restore_params = true;
        Ok(())
    }

    fn restore(&mut self) -> Result<(), String> {
        let mut failures = Vec::new();
        if self.restore_format {
            let mut raw = self.original_format;
            // SAFETY: raw is a saved VIDEO_CAPTURE_MPLANE format for this handle.
            match unsafe {
                v4l2::ioctl(
                    self.handle.fd(),
                    v4l2::vidioc::VIDIOC_S_FMT,
                    &mut raw as *mut _ as *mut std::ffi::c_void,
                )
            } {
                Err(error) if is_device_disconnected_io_error(&error) => return Ok(()),
                Err(error) => failures.push(format!("multi-planar format restore failed: {error}")),
                Ok(()) => {
                    let actual = unsafe { raw.fmt.pix_mp };
                    let original = unsafe { self.original_format.fmt.pix_mp };
                    let actual_width = actual.width;
                    let actual_height = actual.height;
                    let actual_fourcc = actual.pixelformat;
                    let actual_planes = actual.num_planes;
                    let original_width = original.width;
                    let original_height = original.height;
                    let original_fourcc = original.pixelformat;
                    let original_planes = original.num_planes;
                    let layouts_match = if actual_planes == original_planes
                        && actual_planes > 0
                        && actual_planes <= 8
                    {
                        // SAFETY: both copied formats select VIDEO_CAPTURE_MPLANE;
                        // read the packed plane-format arrays without aligned references.
                        let actual_plane_layouts =
                            unsafe { std::ptr::addr_of!(actual.plane_fmt).read_unaligned() };
                        // SAFETY: original_format is the saved VIDEO_CAPTURE_MPLANE G_FMT result.
                        let original_plane_layouts =
                            unsafe { std::ptr::addr_of!(original.plane_fmt).read_unaligned() };
                        actual_plane_layouts[..actual_planes as usize]
                            .iter()
                            .map(|plane| (plane.bytesperline, plane.sizeimage))
                            .eq(original_plane_layouts[..original_planes as usize]
                                .iter()
                                .map(|plane| (plane.bytesperline, plane.sizeimage)))
                    } else {
                        false
                    };
                    if actual_width != original_width
                        || actual_height != original_height
                        || actual_fourcc != original_fourcc
                        || actual_planes != original_planes
                        || !layouts_match
                    {
                        failures.push(format!(
                            "driver restored {}x{} {:?}/{} planes instead of {}x{} {:?}/{} planes",
                            actual_width,
                            actual_height,
                            String::from_utf8_lossy(&actual_fourcc.to_ne_bytes()),
                            actual_planes,
                            original_width,
                            original_height,
                            String::from_utf8_lossy(&original_fourcc.to_ne_bytes()),
                            original_planes
                        ));
                    }
                }
            }
        }
        if self.restore_params
            && let Some(mut params) = self.original_params
        {
            // SAFETY: params is the saved VIDEO_CAPTURE_MPLANE stream parameter union.
            match unsafe {
                v4l2::ioctl(
                    self.handle.fd(),
                    v4l2::vidioc::VIDIOC_S_PARM,
                    &mut params as *mut _ as *mut std::ffi::c_void,
                )
            } {
                Err(error) if is_device_disconnected_io_error(&error) => return Ok(()),
                Err(error) => failures.push(format!(
                    "multi-planar frame interval restore failed: {error}"
                )),
                Ok(()) => {
                    if mplane_frame_interval(&params)
                        != self
                            .original_params
                            .as_ref()
                            .and_then(mplane_frame_interval)
                    {
                        failures.push(
                            "driver did not restore the previous multi-planar frame interval"
                                .into(),
                        );
                    }
                }
            }
        }
        self.restore_format = false;
        self.restore_params = false;
        match failures.is_empty() {
            true => Ok(()),
            false => Err(failures.join("; ")),
        }
    }
}

impl Drop for V4l2MplaneModeRestore {
    fn drop(&mut self) {
        let tracker = Arc::clone(&self.tracker);
        tracker.complete(self.restore());
    }
}

struct V4l2BufferPoolOwner {
    handle: Arc<v4l::device::Handle>,
    buffer_type: u32,
    mode_restore: Option<V4l2ModeRestore>,
    mplane_mode_restore: Option<V4l2MplaneModeRestore>,
}

impl Drop for V4l2BufferPoolOwner {
    fn drop(&mut self) {
        let mut request = v4l2_requestbuffers {
            count: 0,
            type_: self.buffer_type,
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
        if let Some(restore) = self.mode_restore.take() {
            drop(restore);
        }
        if let Some(restore) = self.mplane_mode_restore.take() {
            drop(restore);
        }
    }
}

struct V4l2MappedMemoryPlane {
    address: usize,
    length: usize,
    mmap_offset: u32,
    dma_buf_fd: Option<OwnedFd>,
}

struct V4l2MappedBuffer {
    planes: Vec<V4l2MappedMemoryPlane>,
    _handle: Arc<v4l::device::Handle>,
}

impl Drop for V4l2MappedBuffer {
    fn drop(&mut self) {
        for plane in &self.planes {
            // SAFETY: each address/length pair is a mapping returned for this V4L2 buffer.
            let _ = unsafe { v4l2::munmap(plane.address as *mut std::ffi::c_void, plane.length) };
        }
    }
}

struct V4l2StreamingGuard {
    handle: Arc<v4l::device::Handle>,
    buffer_type: u32,
    active: bool,
}

impl V4l2StreamingGuard {
    fn stop(&mut self) -> Result<(), LinuxV4l2CaptureError> {
        if !self.active {
            return Ok(());
        }
        let mut stream_type = self.buffer_type;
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
    frame_transform: Option<FrameTransform>,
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

    fn frame_transform(&self) -> Option<FrameTransform> {
        self.frame_transform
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
    StreamingIoNotSupported,
    FormatQuery(String),
    FormatNegotiation(String),
    InvalidModeRequest,
    ModeRestore(String),
    ModeRestorePending,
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
    DeviceIdentityUnavailable,
    DeviceIdentityChanged {
        expected: String,
        actual: String,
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
            Self::StreamingIoNotSupported => formatter.write_str(
                "V4L2 device does not advertise streaming I/O required for MMAP capture",
            ),
            Self::FormatQuery(reason) => write!(formatter, "V4L2 format query failed: {reason}"),
            Self::FormatNegotiation(reason) => write!(formatter, "V4L2 format negotiation failed: {reason}"),
            Self::InvalidModeRequest => formatter.write_str("V4L2 capture mode dimensions and frame rate must be non-zero and the raw pixel format must be supported"),
            Self::ModeRestore(reason) => write!(formatter, "V4L2 could not restore the device's previous capture mode: {reason}"),
            Self::ModeRestorePending => formatter.write_str("V4L2 mode restore is still pending because a captured frame lease is retained"),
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
            Self::DeviceIdentityUnavailable => formatter.write_str("V4L2 reconnect refused because the device did not report a stable bus identity"),
            Self::DeviceIdentityChanged { expected, actual } => write!(formatter, "V4L2 reconnect refused because the device identity changed (expected {expected}, found {actual})"),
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

#[derive(Clone, Debug, Eq, PartialEq)]
struct V4l2DeviceIdentity {
    driver: String,
    card: String,
    bus: String,
}

impl V4l2DeviceIdentity {
    fn from_capabilities(capabilities: &v4l::capability::Capabilities) -> Self {
        Self {
            driver: capabilities.driver.clone(),
            card: capabilities.card.clone(),
            bus: capabilities.bus.clone(),
        }
    }

    fn describe(&self) -> String {
        format!("{} / {} / {}", self.driver, self.card, self.bus)
    }
}

fn validate_or_store_device_identity(
    stored_identity: &Mutex<Option<V4l2DeviceIdentity>>,
    capabilities: &v4l::capability::Capabilities,
) -> Result<bool, LinuxV4l2CaptureError> {
    let actual = V4l2DeviceIdentity::from_capabilities(capabilities);
    let mut stored = stored_identity
        .lock()
        .map_err(|_| LinuxV4l2CaptureError::DeviceIdentityUnavailable)?;
    match stored.as_ref() {
        None => {
            *stored = Some(actual);
            Ok(false)
        }
        Some(expected) if expected.bus.trim().is_empty() || actual.bus.trim().is_empty() => {
            Err(LinuxV4l2CaptureError::DeviceIdentityUnavailable)
        }
        Some(expected) if expected != &actual => {
            Err(LinuxV4l2CaptureError::DeviceIdentityChanged {
                expected: expected.describe(),
                actual: actual.describe(),
            })
        }
        Some(_) => Ok(true),
    }
}

fn is_disconnect_recovery_error(error: &LinuxV4l2CaptureError) -> bool {
    matches!(
        error,
        LinuxV4l2CaptureError::DeviceDisconnected { .. }
            | LinuxV4l2CaptureError::DeviceOpen {
                class: LinuxV4l2FailureClass::Disconnected,
                ..
            }
    )
}

fn disconnect_recovery_delay(attempt: u32) -> Duration {
    DISCONNECT_RECOVERY_BASE_DELAY.saturating_mul(1_u32 << attempt.min(3))
}

#[cfg(feature = "test-fault-injection")]
fn disconnect_recovery_window() -> Duration {
    (0..DISCONNECT_RECOVERY_ATTEMPTS).fold(Duration::ZERO, |total, attempt| {
        total.saturating_add(disconnect_recovery_delay(attempt))
    })
}

struct V4l2CaptureWorkerControl {
    stop_receiver: Receiver<()>,
    ready_sender: SyncSender<Result<(VideoFormat, LinuxV4l2NegotiatedMode), LinuxV4l2CaptureError>>,
    requested_mode: Option<LinuxV4l2CaptureModeRequest>,
    mode_restore: Arc<ModeRestoreTracker>,
    stored_identity: Mutex<Option<V4l2DeviceIdentity>>,
    stable_id: Option<String>,
    started_once: std::sync::atomic::AtomicBool,
    fault_injection: V4l2TestFaultInjection,
}

fn capture_worker(
    path: PathBuf,
    frames: Arc<VideoFrameQueue>,
    metrics: Arc<CaptureStats>,
    requested_mode: Option<LinuxV4l2CaptureModeRequest>,
    control: &V4l2CaptureWorkerControl,
) -> Result<(), LinuxV4l2CaptureError> {
    let stop_receiver = &control.stop_receiver;
    let ready_sender = &control.ready_sender;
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
    let is_recovery = validate_or_store_device_identity(&control.stored_identity, &capabilities)?;
    let single_planar = capabilities
        .capabilities
        .contains(DeviceFlags::VIDEO_CAPTURE);
    let multi_planar = capabilities
        .capabilities
        .contains(DeviceFlags::VIDEO_CAPTURE_MPLANE);
    if !single_planar && !multi_planar {
        let error = LinuxV4l2CaptureError::NotCaptureDevice;
        let _ = ready_sender.send(Err(error.clone()));
        return Err(error);
    }
    if !capabilities.capabilities.contains(DeviceFlags::STREAMING) {
        let error = LinuxV4l2CaptureError::StreamingIoNotSupported;
        let _ = ready_sender.send(Err(error.clone()));
        return Err(error);
    }
    if !single_planar {
        return capture_worker_multiplanar(
            device,
            frames,
            metrics,
            requested_mode,
            control,
            is_recovery,
        );
    }

    let current_format = match device.format() {
        Ok(format) => format,
        Err(error) => {
            let capture_error = map_io_error("current format query", error);
            let _ = ready_sender.send(Err(capture_error.clone()));
            return Err(capture_error);
        }
    };
    let original_params = if requested_mode.is_some() {
        match device.params() {
            Ok(params) => Some(params),
            Err(error) => {
                let error = map_io_error("current frame interval query", error);
                let _ = ready_sender.send(Err(error.clone()));
                return Err(error);
            }
        }
    } else {
        device.params().ok()
    };
    control.mode_restore.reset();
    let mut mode_restore = V4l2ModeRestore::new(
        device.handle(),
        current_format,
        original_params,
        Arc::clone(&control.mode_restore),
    );
    let (selected_format, negotiated_params) = match requested_mode {
        Some(request) => {
            if let Err(error) = mode_restore.mark_changed_mode() {
                let _ = ready_sender.send(Err(error.clone()));
                return Err(error);
            }
            let selected = match device.set_format(&Format::new(
                request.width,
                request.height,
                FourCC::new(&request.pixel_format),
            )) {
                Ok(format) => format,
                Err(error) => {
                    let error = map_io_error("requested raw capture mode", error);
                    let _ = ready_sender.send(Err(error.clone()));
                    return Err(error);
                }
            };
            let selected_params =
                match device.set_params(&CaptureParameters::new(v4l::fraction::Fraction::new(
                    request.frame_rate_denominator,
                    request.frame_rate_numerator,
                ))) {
                    Ok(params) => params,
                    Err(error) => {
                        let error = LinuxV4l2CaptureError::FormatNegotiation(format!(
                            "requested frame rate {}/{} could not be applied: {error}",
                            request.frame_rate_numerator, request.frame_rate_denominator
                        ));
                        let _ = ready_sender.send(Err(error.clone()));
                        return Err(error);
                    }
                };
            (selected, Some(selected_params))
        }
        None => match select_capture_format(&device, current_format, &mut mode_restore) {
            Ok(format) => (format, device.params().ok()),
            Err(error) => {
                let _ = ready_sender.send(Err(error.clone()));
                return Err(error);
            }
        },
    };
    let conversion = match RawFrameConversion::new(
        selected_format.fourcc.repr,
        selected_format.width,
        selected_format.height,
        selected_format.stride,
    ) {
        Ok(conversion) => conversion,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let mut video_format = match capture_video_format(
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
    video_format.colorimetry = match capture_colorimetry(&device) {
        Ok(colorimetry) => colorimetry,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let negotiated_mode = negotiated_v4l2_mode(selected_format, negotiated_params);
    let frame_transform = query_frame_transform(&device);
    let restore_for_pool = if mode_restore.restore_format || mode_restore.restore_params {
        Some(mode_restore)
    } else {
        control.mode_restore.complete(Ok(()));
        None
    };
    let release_queue = Arc::new(ArrayQueue::new(MMAP_BUFFER_COUNT as usize * 2));
    let outstanding = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (_pool_owner, buffers) = match create_mmap_buffers(
        &device,
        Arc::clone(&release_queue),
        Arc::clone(&outstanding),
        Arc::clone(&metrics),
        restore_for_pool,
        frame_transform,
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
        buffer_type: Type::VideoCapture as u32,
        active: true,
    };
    if !control.started_once.load(Ordering::Acquire) {
        if ready_sender
            .send(Ok((video_format.clone(), negotiated_mode)))
            .is_err()
        {
            stream_guard.stop()?;
            return Ok(());
        }
        control.started_once.store(true, Ordering::Release);
    } else if is_recovery {
        metrics
            .successful_recoveries
            .fetch_add(1, Ordering::Relaxed);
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
            conversion.as_ref(),
            stream_started,
            &metrics,
        ) {
            Ok(frame) => {
                if frame.cpu_bytes().is_some() {
                    // Conversion output owns its pixels, so no driver lease
                    // crosses into downstream inference/preview processing.
                    queue_v4l2_buffer(handle.fd(), index)?;
                }
                enqueue_frame(&frames, &metrics, frame);
                if control
                    .fault_injection
                    .take_disconnect_fault(metrics.frames_received.load(Ordering::Relaxed))
                {
                    return Err(LinuxV4l2CaptureError::DeviceDisconnected {
                        operation: "test fault injection",
                        reason: "injected one-time disconnect after a captured frame".into(),
                    });
                }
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

fn capture_worker_multiplanar(
    device: Device,
    frames: Arc<VideoFrameQueue>,
    metrics: Arc<CaptureStats>,
    requested_mode: Option<LinuxV4l2CaptureModeRequest>,
    control: &V4l2CaptureWorkerControl,
    is_recovery: bool,
) -> Result<(), LinuxV4l2CaptureError> {
    let ready_sender = &control.ready_sender;
    let handle = device.handle();
    let current_format = match query_mplane_format(handle.fd()) {
        Ok(format) => format,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let original_params = if requested_mode.is_some() {
        match query_mplane_params(handle.fd()) {
            Ok(params) => Some(params),
            Err(error) => {
                let _ = ready_sender.send(Err(error.clone()));
                return Err(error);
            }
        }
    } else {
        query_mplane_params(handle.fd()).ok()
    };
    control.mode_restore.reset();
    let mut mode_restore = V4l2MplaneModeRestore::new(
        Arc::clone(&handle),
        current_format,
        original_params,
        Arc::clone(&control.mode_restore),
    );

    let configured: Result<_, LinuxV4l2CaptureError> = (|| match requested_mode {
        Some(request) => {
            mode_restore.mark_changed_mode()?;
            let fourcc = choose_mplane_fourcc(handle.fd(), request.pixel_format)?;
            let selected = set_mplane_format(handle.fd(), request.width, request.height, fourcc)?;
            mplane_video_format(&selected)?;
            let params = set_mplane_frame_rate(
                handle.fd(),
                request.frame_rate_numerator,
                request.frame_rate_denominator,
            )?;
            Ok((selected, Some(params)))
        }
        None if mplane_video_format(&current_format).is_ok() => {
            Ok((current_format, query_mplane_params(handle.fd()).ok()))
        }
        None => {
            let (width, height, current_fourcc, _) = mplane_format_details(&current_format)?;
            let logical_preference = if current_fourcc == *b"NM12" {
                *b"NV12"
            } else {
                current_fourcc
            };
            mode_restore.mark_changed_mode()?;
            let fourcc = choose_mplane_fourcc(handle.fd(), logical_preference)?;
            let selected = set_mplane_format(handle.fd(), width, height, fourcc)?;
            mplane_video_format(&selected)?;
            Ok((selected, query_mplane_params(handle.fd()).ok()))
        }
    })();
    let (selected_format, negotiated_params) = match configured {
        Ok(configured) => configured,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let video_format = match mplane_video_format(&selected_format) {
        Ok(format) => format,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let negotiated_mode = match mplane_negotiated_mode(&selected_format, negotiated_params.as_ref())
    {
        Ok(mode) => mode,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let plane_count = match mplane_format_details(&selected_format) {
        Ok((_, _, _, strides)) => strides.len(),
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let frame_transform = query_frame_transform(&device);
    let restore_for_pool = if mode_restore.restore_format || mode_restore.restore_params {
        Some(mode_restore)
    } else {
        control.mode_restore.complete(Ok(()));
        None
    };
    let release_queue = Arc::new(ArrayQueue::new(MMAP_BUFFER_COUNT as usize * 2));
    let outstanding = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (_pool_owner, buffers) = match create_mplane_mmap_buffers(
        &device,
        plane_count,
        Arc::clone(&release_queue),
        Arc::clone(&outstanding),
        Arc::clone(&metrics),
        restore_for_pool,
        frame_transform,
    ) {
        Ok(buffers) => buffers,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };

    for (index, buffer) in buffers.iter().enumerate() {
        queue_v4l2_mplane_buffer(handle.fd(), index, buffer, plane_count)?;
    }
    let mut stream_type = Type::VideoCaptureMplane as u32;
    // SAFETY: all allocated multi-planar MMAP buffers are queued.
    unsafe {
        v4l2::ioctl(
            handle.fd(),
            v4l2::vidioc::VIDIOC_STREAMON,
            &mut stream_type as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar MMAP stream start", error))?;
    let mut stream_guard = V4l2StreamingGuard {
        handle: Arc::clone(&handle),
        buffer_type: Type::VideoCaptureMplane as u32,
        active: true,
    };
    if !control.started_once.load(Ordering::Acquire) {
        if ready_sender
            .send(Ok((video_format.clone(), negotiated_mode)))
            .is_err()
        {
            stream_guard.stop()?;
            return Ok(());
        }
        control.started_once.store(true, Ordering::Release);
    } else if is_recovery {
        metrics
            .successful_recoveries
            .fetch_add(1, Ordering::Relaxed);
    }

    let mut native_format = video_format.clone();
    for plane in &mut native_format.planes {
        plane.offset = None;
    }
    let stream_started = Instant::now();
    loop {
        while let Some(index) = release_queue.pop() {
            if stream_guard.active {
                let Some(buffer) = buffers.get(index) else {
                    return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
                };
                queue_v4l2_mplane_buffer(handle.fd(), index, buffer, plane_count)?;
                outstanding.fetch_sub(1, Ordering::AcqRel);
                metrics
                    .native_buffers_released
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
        match control.stop_receiver.try_recv() {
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
            Err(error) => return Err(map_io_error("multi-planar frame readiness poll", error)),
        }

        let mut planes = [unsafe { mem::zeroed::<v4l2_plane>() }; 8];
        let mut raw = v4l2_buffer {
            type_: Type::VideoCaptureMplane as u32,
            memory: Memory::Mmap as u32,
            length: u32::try_from(plane_count)
                .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
            ..unsafe { mem::zeroed() }
        };
        raw.m = v4l2_buffer__bindgen_ty_1 {
            planes: planes.as_mut_ptr(),
        };
        // SAFETY: `planes` remains alive and has the negotiated plane count for DQBUF.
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
            return Err(map_io_error("multi-planar frame dequeue", error));
        }
        if raw.length as usize != plane_count {
            return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
        }
        let index = raw.index as usize;
        let Some(buffer) = buffers.get(index) else {
            return Err(LinuxV4l2CaptureError::Io {
                operation: "multi-planar frame dequeue",
                reason: format!("driver returned an out-of-range MMAP index {index}"),
            });
        };
        match native_v4l2_mplane_frame(
            raw,
            &planes[..plane_count],
            buffer,
            &video_format,
            &native_format,
            stream_started,
            &metrics,
        ) {
            Ok(frame) => {
                enqueue_frame(&frames, &metrics, frame);
                if control
                    .fault_injection
                    .take_disconnect_fault(metrics.frames_received.load(Ordering::Relaxed))
                {
                    return Err(LinuxV4l2CaptureError::DeviceDisconnected {
                        operation: "test fault injection",
                        reason: "injected one-time disconnect after a captured multi-planar frame"
                            .into(),
                    });
                }
            }
            Err(LinuxV4l2CaptureError::CorruptDriverFrame)
            | Err(LinuxV4l2CaptureError::FrameBufferTruncated { .. })
            | Err(LinuxV4l2CaptureError::InvalidFrameFormat(_)) => {
                metrics.frames_rejected.fetch_add(1, Ordering::Relaxed);
                queue_v4l2_mplane_buffer(handle.fd(), index, buffer, plane_count)?;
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
    mode_restore: Option<V4l2ModeRestore>,
    frame_transform: Option<FrameTransform>,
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
        buffer_type: Type::VideoCapture as u32,
        mode_restore,
        mplane_mode_restore: None,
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
                planes: vec![V4l2MappedMemoryPlane {
                    address: address as usize,
                    length,
                    mmap_offset: unsafe { raw.m.offset },
                    dma_buf_fd: export_v4l2_dmabuf_plane(
                        &handle,
                        index,
                        Type::VideoCapture as u32,
                        0,
                    )
                    .inspect(|_| {
                        stats
                            .dmabuf_exported_buffers
                            .fetch_add(1, Ordering::Relaxed);
                    }),
                }],
                _handle: Arc::clone(&handle),
            },
            _pool: Arc::clone(&pool),
            view: UnsafeCell::new(V4l2FrameView::default()),
            leases: std::sync::atomic::AtomicUsize::new(0),
            release_queue: Arc::clone(&release_queue),
            outstanding: Arc::clone(&outstanding),
            stats: Arc::clone(&stats),
            frame_transform,
        }));
    }
    Ok((pool, buffers))
}

fn create_mplane_mmap_buffers(
    device: &Device,
    plane_count: usize,
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding: Arc<std::sync::atomic::AtomicUsize>,
    stats: Arc<CaptureStats>,
    mplane_mode_restore: Option<V4l2MplaneModeRestore>,
    frame_transform: Option<FrameTransform>,
) -> Result<
    (
        Arc<V4l2BufferPoolOwner>,
        Vec<Arc<LinuxV4l2NativeVideoFrame>>,
    ),
    LinuxV4l2CaptureError,
> {
    if plane_count == 0 || plane_count > 8 {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "multi-planar MMAP allocation",
            reason: format!("invalid memory-plane count {plane_count}"),
        });
    }
    let handle = device.handle();
    let buffer_type = Type::VideoCaptureMplane as u32;
    let mut request = v4l2_requestbuffers {
        count: MMAP_BUFFER_COUNT,
        type_: buffer_type,
        memory: Memory::Mmap as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: request uses the negotiated multi-planar capture queue.
    unsafe {
        v4l2::ioctl(
            handle.fd(),
            v4l2::vidioc::VIDIOC_REQBUFS,
            &mut request as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar MMAP buffer allocation", error))?;
    let pool = Arc::new(V4l2BufferPoolOwner {
        handle: Arc::clone(&handle),
        buffer_type,
        mode_restore: None,
        mplane_mode_restore,
    });
    if request.count < 2 {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "multi-planar MMAP capture buffer allocation",
            reason: format!("driver returned only {} buffer(s)", request.count),
        });
    }
    stats
        .mmap_buffers
        .store(u64::from(request.count), Ordering::Relaxed);
    let mut buffers = Vec::with_capacity(request.count as usize);
    for index in 0..request.count {
        let mut planes = [unsafe { mem::zeroed::<v4l2_plane>() }; 8];
        let mut raw = v4l2_buffer {
            index,
            type_: buffer_type,
            memory: Memory::Mmap as u32,
            length: u32::try_from(plane_count)
                .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
            ..unsafe { mem::zeroed() }
        };
        raw.m = v4l2_buffer__bindgen_ty_1 {
            planes: planes.as_mut_ptr(),
        };
        // SAFETY: `planes` is alive and sized for the negotiated plane count.
        unsafe {
            v4l2::ioctl(
                handle.fd(),
                v4l2::vidioc::VIDIOC_QUERYBUF,
                &mut raw as *mut _ as *mut std::ffi::c_void,
            )
        }
        .map_err(|error| map_io_error("multi-planar MMAP buffer query", error))?;
        if raw.length as usize != plane_count {
            return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
        }
        let mut mapping = V4l2MappedBuffer {
            planes: Vec::with_capacity(plane_count),
            _handle: Arc::clone(&handle),
        };
        let mut exported_any_plane = false;
        for (plane_index, query_plane) in planes[..plane_count].iter().enumerate() {
            let length = query_plane.length as usize;
            let mmap_offset = unsafe { query_plane.m.mem_offset };
            if length == 0 {
                return Err(LinuxV4l2CaptureError::FrameLayoutOverflow);
            }
            // SAFETY: QUERYBUF supplied this plane's MMAP offset and length.
            let address = unsafe {
                v4l2::mmap(
                    ptr::null_mut(),
                    length,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    handle.fd(),
                    mmap_offset as libc::off_t,
                )
            }
            .map_err(|error| map_io_error("multi-planar MMAP plane mapping", error))?;
            if address == libc::MAP_FAILED {
                return Err(map_io_error(
                    "multi-planar MMAP plane mapping",
                    io::Error::last_os_error(),
                ));
            }
            let dma_buf_fd = export_v4l2_dmabuf_plane(
                &handle,
                index,
                buffer_type,
                u32::try_from(plane_index)
                    .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
            );
            exported_any_plane |= dma_buf_fd.is_some();
            mapping.planes.push(V4l2MappedMemoryPlane {
                address: address as usize,
                length,
                mmap_offset,
                dma_buf_fd,
            });
        }
        if exported_any_plane {
            stats
                .dmabuf_exported_buffers
                .fetch_add(1, Ordering::Relaxed);
        }
        buffers.push(Arc::new(LinuxV4l2NativeVideoFrame {
            index: index as usize,
            mapping,
            _pool: Arc::clone(&pool),
            view: UnsafeCell::new(V4l2FrameView::default()),
            leases: std::sync::atomic::AtomicUsize::new(0),
            release_queue: Arc::clone(&release_queue),
            outstanding: Arc::clone(&outstanding),
            stats: Arc::clone(&stats),
            frame_transform,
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

fn queue_v4l2_mplane_buffer(
    fd: i32,
    index: usize,
    buffer: &LinuxV4l2NativeVideoFrame,
    plane_count: usize,
) -> Result<(), LinuxV4l2CaptureError> {
    if buffer.mapping.planes.len() != plane_count {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }
    let mut planes = [unsafe { mem::zeroed::<v4l2_plane>() }; 8];
    for (plane, mapping) in planes[..plane_count]
        .iter_mut()
        .zip(buffer.mapping.planes.iter())
    {
        plane.length = u32::try_from(mapping.length)
            .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        plane.m = v4l2_plane__bindgen_ty_1 {
            mem_offset: mapping.mmap_offset,
        };
    }
    let mut raw = v4l2_buffer {
        index: u32::try_from(index).map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
        type_: Type::VideoCaptureMplane as u32,
        memory: Memory::Mmap as u32,
        length: u32::try_from(plane_count)
            .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
        ..unsafe { mem::zeroed() }
    };
    raw.m = v4l2_buffer__bindgen_ty_1 {
        planes: planes.as_mut_ptr(),
    };
    // SAFETY: all plane descriptors point to MMAP planes owned by this stream.
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_QBUF,
            &mut raw as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("multi-planar MMAP buffer queue", error))
}

fn select_capture_format(
    device: &Device,
    current: Format,
    mode_restore: &mut V4l2ModeRestore,
) -> Result<Format, LinuxV4l2CaptureError> {
    if capture_video_format(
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
        if capture_video_format(candidate, current.width, current.height, 0).is_err() {
            continue;
        }
        mode_restore.mark_changed_mode()?;
        match device.set_format(&Format::new(
            current.width,
            current.height,
            FourCC::new(&candidate),
        )) {
            Ok(negotiated) => match capture_video_format(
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
    conversion: Option<&RawFrameConversion>,
    stream_started: Instant,
    metrics: &CaptureStats,
) -> Result<VideoFrame, LinuxV4l2CaptureError> {
    if BufferFlags::from(metadata.flags).contains(BufferFlags::ERROR) {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }

    let bytes_used = usize::try_from(metadata.bytesused)
        .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    let Some(memory_plane) = buffer.mapping.planes.first() else {
        return Err(LinuxV4l2CaptureError::FrameLayoutOverflow);
    };
    if bytes_used > memory_plane.length {
        return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required: bytes_used,
            actual: memory_plane.length,
        });
    }
    let flags = BufferFlags::from(metadata.flags);
    let timestamp = v4l::timestamp::Timestamp::from(metadata.timestamp);
    let (timestamp_ns, clock_domain) = if flags.contains(BufferFlags::TIMESTAMP_MONOTONIC)
        && timestamp.sec >= 0
        && timestamp.usec >= 0
    {
        metrics
            .driver_monotonic_timestamps
            .fetch_add(1, Ordering::Relaxed);
        (
            ((timestamp.sec as u128 * 1_000_000_000) + (timestamp.usec as u128 * 1_000))
                .min(u64::MAX as u128) as u64,
            TimestampClockDomain::SystemMonotonic,
        )
    } else {
        metrics.fallback_timestamps.fetch_add(1, Ordering::Relaxed);
        (
            stream_started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
            TimestampClockDomain::Unknown,
        )
    };
    if let Some(conversion) = conversion {
        // SAFETY: DQBUF owns this index for the duration of this copy, and
        // bytes_used was checked against the live read-only MMAP mapping.
        let source =
            unsafe { std::slice::from_raw_parts(memory_plane.address as *const u8, bytes_used) };
        let mut pixels = Vec::new();
        conversion.convert_into(source, &mut pixels)?;
        metrics
            .owned_cpu_copy_bytes
            .fetch_add(pixels.len() as u64, Ordering::Relaxed);
        metrics.cpu_mapped_frames.fetch_add(1, Ordering::Relaxed);
        metrics
            .cpu_mapped_bytes
            .fetch_add(bytes_used as u64, Ordering::Relaxed);
        return VideoFrame::from_cpu_with_transform(
            VideoFrameMetadata {
                sequence: u64::from(metadata.sequence),
                timestamp_ns,
                clock_domain,
                format: mapped_format.clone(),
            },
            Arc::from(pixels),
            buffer.frame_transform,
        )
        .map_err(LinuxV4l2CaptureError::InvalidFrameFormat);
    }
    let mut planes = [V4l2PlaneView::default(); 2];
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
            address: memory_plane.address + offset,
            length,
            row_stride: layout.row_stride,
            rows: layout.rows,
            dma_buf: memory_plane.dma_buf_fd.as_ref().map(|fd| {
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
    let resource: Arc<dyn NativeFrameResource> = buffer.clone();
    let frame = VideoFrame::from_native(
        VideoFrameMetadata {
            sequence: u64::from(metadata.sequence),
            timestamp_ns,
            clock_domain,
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

fn mplane_plane_payload_range(
    bytes_used: u32,
    data_offset: u32,
    mapped_length: usize,
    logical_offset: Option<usize>,
    row_stride: usize,
    rows: usize,
) -> Result<(usize, usize), LinuxV4l2CaptureError> {
    let bytes_used = bytes_used as usize;
    let data_offset = data_offset as usize;
    if data_offset > bytes_used {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }
    if bytes_used > mapped_length {
        return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required: bytes_used,
            actual: mapped_length,
        });
    }
    let length = row_stride
        .checked_mul(rows)
        .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    let logical_offset = logical_offset.unwrap_or(0);
    let logical_end = logical_offset
        .checked_add(length)
        .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    let payload_length = bytes_used - data_offset;
    if logical_end > payload_length {
        return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required: data_offset
                .checked_add(logical_end)
                .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?,
            actual: bytes_used,
        });
    }
    Ok((
        data_offset
            .checked_add(logical_offset)
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?,
        length,
    ))
}

fn native_v4l2_mplane_frame(
    metadata: v4l2_buffer,
    memory_planes: &[v4l2_plane],
    buffer: &Arc<LinuxV4l2NativeVideoFrame>,
    mapped_format: &VideoFormat,
    frame_format: &VideoFormat,
    stream_started: Instant,
    metrics: &CaptureStats,
) -> Result<VideoFrame, LinuxV4l2CaptureError> {
    if BufferFlags::from(metadata.flags).contains(BufferFlags::ERROR) {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }
    if memory_planes.is_empty()
        || memory_planes.len() != buffer.mapping.planes.len()
        || mapped_format.planes.len() > 2
    {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }
    let mut views = [V4l2PlaneView::default(); 2];
    let total_bytes_used = memory_planes
        .iter()
        .try_fold(0_usize, |total, plane| {
            total.checked_add(plane.bytesused as usize)
        })
        .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    for (logical_index, layout) in mapped_format.planes.iter().enumerate() {
        let memory_index = if layout.offset.is_some() {
            0
        } else {
            logical_index
        };
        let Some(memory) = buffer.mapping.planes.get(memory_index) else {
            return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
        };
        let Some(metadata_plane) = memory_planes.get(memory_index) else {
            return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
        };
        let (offset, length) = mplane_plane_payload_range(
            metadata_plane.bytesused,
            metadata_plane.data_offset,
            memory.length,
            layout.offset,
            layout.row_stride,
            layout.rows,
        )?;
        views[logical_index] = V4l2PlaneView {
            address: memory
                .address
                .checked_add(offset)
                .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?,
            length,
            row_stride: layout.row_stride,
            rows: layout.rows,
            dma_buf: memory.dma_buf_fd.as_ref().map(|fd| {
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
    // The dequeued buffer has no outstanding leases: it is requeued only after
    // the previous frame's final consumer released its native resource.
    unsafe {
        buffer.update(V4l2FrameView {
            planes: views,
            plane_count: mapped_format.planes.len(),
        })
    };
    let flags = BufferFlags::from(metadata.flags);
    let timestamp = v4l::timestamp::Timestamp::from(metadata.timestamp);
    let (timestamp_ns, clock_domain) = if flags.contains(BufferFlags::TIMESTAMP_MONOTONIC)
        && timestamp.sec >= 0
        && timestamp.usec >= 0
    {
        metrics
            .driver_monotonic_timestamps
            .fetch_add(1, Ordering::Relaxed);
        (
            ((timestamp.sec as u128 * 1_000_000_000) + (timestamp.usec as u128 * 1_000))
                .min(u64::MAX as u128) as u64,
            TimestampClockDomain::SystemMonotonic,
        )
    } else {
        metrics.fallback_timestamps.fetch_add(1, Ordering::Relaxed);
        (
            stream_started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
            TimestampClockDomain::Unknown,
        )
    };
    let resource: Arc<dyn NativeFrameResource> = buffer.clone();
    let frame = VideoFrame::from_native(
        VideoFrameMetadata {
            sequence: u64::from(metadata.sequence),
            timestamp_ns,
            clock_domain,
            format: frame_format.clone(),
        },
        resource,
    )
    .map_err(LinuxV4l2CaptureError::InvalidFrameFormat)?;
    metrics.native_frames.fetch_add(1, Ordering::Relaxed);
    metrics.cpu_mapped_frames.fetch_add(1, Ordering::Relaxed);
    metrics
        .cpu_mapped_bytes
        .fetch_add(total_bytes_used as u64, Ordering::Relaxed);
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

fn export_v4l2_dmabuf_plane(
    handle: &Arc<v4l::device::Handle>,
    index: u32,
    buffer_type: u32,
    plane: u32,
) -> Option<OwnedFd> {
    let mut exported = v4l2_exportbuffer {
        type_: buffer_type,
        index,
        plane,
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

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    use super::*;

    pub fn normalize_raw_frame(
        fourcc: [u8; 4],
        width: u32,
        height: u32,
        stride: u32,
        source: &[u8],
        output: &mut Vec<u8>,
    ) -> Result<VideoFormat, LinuxV4l2CaptureError> {
        let conversion = RawFrameConversion::new(fourcc, width, height, stride)?
            .ok_or_else(|| LinuxV4l2CaptureError::UnsupportedPixelFormat(fourcc_string(fourcc)))?;
        conversion.convert_into(source, output)?;
        Ok(conversion.output)
    }

    #[derive(Clone, Copy)]
    pub enum RecoveryErrorCase {
        DeviceDisconnected,
        DeviceOpenDisconnected,
        DeviceBusy,
    }

    pub fn validate_bus_identity(
        original_bus: Option<&str>,
        candidate_bus: &str,
    ) -> Result<bool, LinuxV4l2CaptureError> {
        let stored = Mutex::new(None);
        if let Some(bus) = original_bus {
            validate_or_store_device_identity(&stored, &capabilities(bus))?;
        }
        validate_or_store_device_identity(&stored, &capabilities(candidate_bus))
    }

    pub fn select_recovery_path(
        requested_path: &str,
        expected_stable_id: Option<&str>,
        candidates: &[(&str, Option<&str>)],
    ) -> Option<String> {
        let candidates = candidates
            .iter()
            .map(|(path, stable_id)| (PathBuf::from(path), stable_id.map(str::to_owned)))
            .collect::<Vec<_>>();
        select_v4l2_recovery_path(Path::new(requested_path), expected_stable_id, &candidates)
            .map(|path| path.display().to_string())
    }

    pub fn is_recoverable_disconnect(case: RecoveryErrorCase) -> bool {
        let error = match case {
            RecoveryErrorCase::DeviceDisconnected => LinuxV4l2CaptureError::DeviceDisconnected {
                operation: "poll",
                reason: "device removed".into(),
            },
            RecoveryErrorCase::DeviceOpenDisconnected => LinuxV4l2CaptureError::DeviceOpen {
                path: "/dev/video0".into(),
                class: LinuxV4l2FailureClass::Disconnected,
                reason: "not found".into(),
            },
            RecoveryErrorCase::DeviceBusy => LinuxV4l2CaptureError::DeviceBusy {
                operation: "open",
                reason: "busy".into(),
            },
        };
        is_disconnect_recovery_error(&error)
    }

    pub fn recovery_delay_millis(attempt: u32) -> u128 {
        disconnect_recovery_delay(attempt).as_millis()
    }

    pub fn recovery_attempt_limit() -> u32 {
        DISCONNECT_RECOVERY_ATTEMPTS
    }

    pub fn recovery_window_millis() -> u128 {
        disconnect_recovery_window().as_millis()
    }

    pub fn frame_transform(
        rotation_degrees: Option<i64>,
        mirrored: Option<bool>,
    ) -> Option<FrameTransform> {
        v4l2_frame_transform(rotation_degrees, mirrored)
    }

    pub fn multiplanar_payload_range(
        bytes_used: u32,
        data_offset: u32,
        mapped_length: usize,
        logical_offset: Option<usize>,
        row_stride: usize,
        rows: usize,
    ) -> Result<(usize, usize), LinuxV4l2CaptureError> {
        mplane_plane_payload_range(
            bytes_used,
            data_offset,
            mapped_length,
            logical_offset,
            row_stride,
            rows,
        )
    }

    fn capabilities(bus: &str) -> v4l::capability::Capabilities {
        v4l::capability::Capabilities {
            driver: "uvcvideo".into(),
            card: "Integrated Camera".into(),
            bus: bus.into(),
            version: (1, 0, 0),
            capabilities: DeviceFlags::empty(),
        }
    }
}
