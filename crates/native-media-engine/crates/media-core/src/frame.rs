//! Video frame metadata and storage ownership contracts.
//!
//! The core records layout and lifetime without importing platform handles.
//! Native adapters keep their OS object inside `NativeFrameResource`; CPU
//! access is available only for the explicit pooled/fallback path.

use std::{any::Any, fmt, sync::Arc};

use crate::clock::TimestampClockDomain;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PixelFormat {
    Bgra8,
    Rgba8,
    Rgba16Float,
    Nv12,
    P010,
    Yuyv,
    Gray8,
}

impl PixelFormat {
    fn expected_planes(self) -> usize {
        match self {
            Self::Nv12 | Self::P010 => 2,
            Self::Bgra8 | Self::Rgba8 | Self::Rgba16Float | Self::Yuyv | Self::Gray8 => 1,
        }
    }

    fn minimum_row_bytes(self, width: u32, plane: usize) -> Option<usize> {
        let width = usize::try_from(width).ok()?;
        let bytes_per_pixel = match (self, plane) {
            (Self::Bgra8 | Self::Rgba8, 0) => 4,
            (Self::Rgba16Float, 0) => 8,
            (Self::Nv12, 0 | 1) => 1,
            (Self::P010, 0 | 1) => 2,
            (Self::Yuyv, 0) => 2,
            (Self::Gray8, 0) => 1,
            _ => return None,
        };
        width.checked_mul(bytes_per_pixel)
    }

    fn minimum_plane_rows(self, height: u32, plane: usize) -> Option<usize> {
        let height = usize::try_from(height).ok()?;
        match (self, plane) {
            (Self::Nv12 | Self::P010, 0) => Some(height),
            (Self::Nv12 | Self::P010, 1) => Some(height / 2 + height % 2),
            (Self::Bgra8 | Self::Rgba8 | Self::Rgba16Float | Self::Yuyv | Self::Gray8, 0) => {
                Some(height)
            }
            _ => None,
        }
    }

    fn requires_even_width(self) -> bool {
        matches!(self, Self::Nv12 | Self::P010 | Self::Yuyv)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ColorPrimaries {
    Bt601,
    Bt709,
    Bt2020,
    Ebu3213,
    SmpteC,
    DciP3,
    DisplayP3,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TransferFunction {
    Srgb,
    Bt709,
    Bt2020,
    Bt1886,
    Smpte240M,
    Ebu3213,
    Smpte428,
    Linear,
    Pq,
    Hlg,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MatrixCoefficients {
    Identity,
    Bt601,
    Bt709,
    Bt2020,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ColorRange {
    Full,
    Limited,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Colorimetry {
    pub primaries: ColorPrimaries,
    pub transfer: TransferFunction,
    pub matrix: MatrixCoefficients,
    pub range: ColorRange,
}

impl Default for Colorimetry {
    fn default() -> Self {
        Self {
            primaries: ColorPrimaries::Unknown,
            transfer: TransferFunction::Unknown,
            matrix: MatrixCoefficients::Unknown,
            range: ColorRange::Unknown,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoPlaneLayout {
    /// Byte offset in a shared allocation. Native APIs that expose a separate
    /// address per plane leave this unset; CPU buffers must provide it.
    pub offset: Option<usize>,
    /// Bytes between the start of adjacent rows in this plane.
    pub row_stride: usize,
    /// Number of rows exposed by this plane, including any permitted padding.
    pub rows: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoFormat {
    pub pixel_format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub planes: Vec<VideoPlaneLayout>,
    pub colorimetry: Colorimetry,
    pub bit_depth: u8,
}

impl VideoFormat {
    /// Validate the image geometry and, for CPU storage, verify that every
    /// plane range lies within the supplied allocation.
    pub fn validate(&self, storage_len: Option<usize>) -> Result<(), VideoFrameError> {
        if self.width == 0 || self.height == 0 {
            return Err(VideoFrameError::EmptyDimensions);
        }
        if self.pixel_format.requires_even_width() && !self.width.is_multiple_of(2) {
            return Err(VideoFrameError::OddWidthForFormat {
                format: self.pixel_format,
                width: self.width,
            });
        }
        let expected_bit_depth = match self.pixel_format {
            PixelFormat::P010 => 10,
            PixelFormat::Rgba16Float => 16,
            PixelFormat::Bgra8
            | PixelFormat::Rgba8
            | PixelFormat::Nv12
            | PixelFormat::Yuyv
            | PixelFormat::Gray8 => 8,
        };
        if self.bit_depth != expected_bit_depth {
            return Err(VideoFrameError::BitDepthMismatch {
                format: self.pixel_format,
                expected: expected_bit_depth,
                actual: self.bit_depth,
            });
        }

        let expected_planes = self.pixel_format.expected_planes();
        if self.planes.len() != expected_planes {
            return Err(VideoFrameError::WrongPlaneCount {
                format: self.pixel_format,
                expected: expected_planes,
                actual: self.planes.len(),
            });
        }

        let mut ranges = [(0_usize, 0_usize); 2];
        let mut range_count = 0;
        for (index, plane) in self.planes.iter().enumerate() {
            let minimum_row_bytes = self
                .pixel_format
                .minimum_row_bytes(self.width, index)
                .ok_or(VideoFrameError::InvalidPlaneIndex { index })?;
            if plane.row_stride < minimum_row_bytes {
                return Err(VideoFrameError::RowStrideTooSmall {
                    index,
                    minimum: minimum_row_bytes,
                    actual: plane.row_stride,
                });
            }

            let minimum_rows = self
                .pixel_format
                .minimum_plane_rows(self.height, index)
                .ok_or(VideoFrameError::InvalidPlaneIndex { index })?;
            if plane.rows < minimum_rows {
                return Err(VideoFrameError::PlaneTooShort {
                    index,
                    minimum: minimum_rows,
                    actual: plane.rows,
                });
            }

            if let Some(offset) = plane.offset {
                let plane_len = plane
                    .row_stride
                    .checked_mul(plane.rows)
                    .ok_or(VideoFrameError::PlaneRangeOverflow { index })?;
                let end = offset
                    .checked_add(plane_len)
                    .ok_or(VideoFrameError::PlaneRangeOverflow { index })?;
                for (other_index, (other_start, other_end)) in
                    ranges[..range_count].iter().copied().enumerate()
                {
                    if offset < other_end && other_start < end {
                        return Err(VideoFrameError::OverlappingPlanes {
                            first: other_index,
                            second: index,
                        });
                    }
                }
                if let Some(storage_len) = storage_len {
                    if end > storage_len {
                        return Err(VideoFrameError::CpuStorageTooSmall {
                            required: end,
                            actual: storage_len,
                        });
                    }
                }
                ranges[range_count] = (offset, end);
                range_count += 1;
            } else if storage_len.is_some() {
                return Err(VideoFrameError::CpuPlaneOffsetUnavailable { index });
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoFrameMetadata {
    pub sequence: u64,
    /// Monotonic timestamp in nanoseconds from the source clock.
    pub timestamp_ns: u64,
    /// Clock origin for `timestamp_ns`; unknown timestamps must not be paired
    /// with another stream for synchronization.
    pub clock_domain: TimestampClockDomain,
    pub format: VideoFormat,
}

/// Physical rotation reported by the capture connection for an image frame.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FrameRotation {
    Degrees0,
    Degrees90,
    Degrees180,
    Degrees270,
}

impl FrameRotation {
    pub const fn degrees(self) -> u16 {
        match self {
            Self::Degrees0 => 0,
            Self::Degrees90 => 90,
            Self::Degrees180 => 180,
            Self::Degrees270 => 270,
        }
    }
}

/// Transform that the source has already applied to the frame's pixels.
/// A renderer can use this to avoid guessing about rotation or selfie mirroring.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FrameTransform {
    pub rotation: FrameRotation,
    pub mirrored: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum NativeResourceKind {
    /// A retained native surface available to a GPU processing path.
    GpuSurface,
    /// A retained native resource whose storage is opaque to shared code.
    Opaque,
}

/// Adapter-owned wrapper that retains a native frame resource for as long as
/// a `VideoFrame` is alive. The wrapper must be safe to retain and move across
/// media worker threads. APIs with thread-affine operations must marshal those
/// operations to their owning queue inside the adapter rather than exposing
/// an unchecked native handle to the core.
pub trait NativeFrameResource: Any + Send + Sync {
    fn resource_kind(&self) -> NativeResourceKind;
    fn device_identity(&self) -> Option<&str>;
    fn debug_label(&self) -> &str;
    /// Optional image transform applied by the native capture connection.
    /// Adapters that do not expose a native orientation keep the default.
    fn frame_transform(&self) -> Option<FrameTransform> {
        None
    }
    fn as_any(&self) -> &dyn Any;

    /// Called for each `VideoFrame` value that retains this native resource.
    /// Adapters use this to keep the underlying producer buffer leased across
    /// frame clones without exposing native ownership to the core.
    fn retain_lease(&self) {}

    /// Called once for each retained `VideoFrame` value when it is dropped.
    fn release_lease(&self) {}
}

#[derive(Clone)]
enum FrameStorage {
    Cpu(Arc<[u8]>),
    Native(Arc<dyn NativeFrameResource>),
}

impl fmt::Debug for FrameStorage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cpu(bytes) => formatter
                .debug_struct("Cpu")
                .field("length", &bytes.len())
                .finish(),
            Self::Native(resource) => formatter
                .debug_struct("Native")
                .field("kind", &resource.resource_kind())
                .field("device_identity", &resource.device_identity())
                .field("label", &resource.debug_label())
                .finish(),
        }
    }
}

/// A frame owns either a CPU allocation or a retained native resource. Its
/// metadata is always explicit and never inferred from a pixel pointer.
#[derive(Debug)]
pub struct VideoFrame {
    metadata: VideoFrameMetadata,
    storage: FrameStorage,
    transform: Option<FrameTransform>,
}

impl Clone for VideoFrame {
    fn clone(&self) -> Self {
        if let FrameStorage::Native(resource) = &self.storage {
            resource.retain_lease();
        }
        Self {
            metadata: self.metadata.clone(),
            storage: self.storage.clone(),
            transform: self.transform,
        }
    }
}

impl Drop for VideoFrame {
    fn drop(&mut self) {
        if let FrameStorage::Native(resource) = &self.storage {
            resource.release_lease();
        }
    }
}

impl VideoFrame {
    pub fn from_cpu(
        metadata: VideoFrameMetadata,
        bytes: Arc<[u8]>,
    ) -> Result<Self, VideoFrameError> {
        Self::from_cpu_with_transform(metadata, bytes, None)
    }

    /// Preserve capture orientation when normalizing a native frame into CPU
    /// storage. The transform describes the pixels; it does not rotate them.
    pub fn from_cpu_with_transform(
        metadata: VideoFrameMetadata,
        bytes: Arc<[u8]>,
        transform: Option<FrameTransform>,
    ) -> Result<Self, VideoFrameError> {
        metadata.format.validate(Some(bytes.len()))?;
        Ok(Self {
            metadata,
            storage: FrameStorage::Cpu(bytes),
            transform,
        })
    }

    pub fn from_native(
        metadata: VideoFrameMetadata,
        resource: Arc<dyn NativeFrameResource>,
    ) -> Result<Self, VideoFrameError> {
        metadata.format.validate(None)?;
        resource.retain_lease();
        Ok(Self {
            metadata,
            storage: FrameStorage::Native(resource),
            transform: None,
        })
    }

    pub fn metadata(&self) -> &VideoFrameMetadata {
        &self.metadata
    }

    pub fn native_resource_kind(&self) -> Option<NativeResourceKind> {
        match &self.storage {
            FrameStorage::Cpu(_) => None,
            FrameStorage::Native(resource) => Some(resource.resource_kind()),
        }
    }

    pub fn native_resource(&self) -> Option<&dyn NativeFrameResource> {
        match &self.storage {
            FrameStorage::Cpu(_) => None,
            FrameStorage::Native(resource) => Some(resource.as_ref()),
        }
    }

    /// Capture transform preserved during CPU conversion or supplied by the
    /// native resource. Adapters without such metadata return `None`.
    pub fn frame_transform(&self) -> Option<FrameTransform> {
        self.transform
            .or_else(|| self.native_resource()?.frame_transform())
    }

    pub fn cpu_bytes(&self) -> Option<&[u8]> {
        match &self.storage {
            FrameStorage::Cpu(bytes) => Some(bytes),
            FrameStorage::Native(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoFrameError {
    EmptyDimensions,
    OddWidthForFormat {
        format: PixelFormat,
        width: u32,
    },
    BitDepthMismatch {
        format: PixelFormat,
        expected: u8,
        actual: u8,
    },
    WrongPlaneCount {
        format: PixelFormat,
        expected: usize,
        actual: usize,
    },
    InvalidPlaneIndex {
        index: usize,
    },
    RowStrideTooSmall {
        index: usize,
        minimum: usize,
        actual: usize,
    },
    PlaneTooShort {
        index: usize,
        minimum: usize,
        actual: usize,
    },
    PlaneRangeOverflow {
        index: usize,
    },
    OverlappingPlanes {
        first: usize,
        second: usize,
    },
    CpuStorageTooSmall {
        required: usize,
        actual: usize,
    },
    CpuPlaneOffsetUnavailable {
        index: usize,
    },
}

impl fmt::Display for VideoFrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "invalid video frame layout: {self:?}")
    }
}

impl std::error::Error for VideoFrameError {}
