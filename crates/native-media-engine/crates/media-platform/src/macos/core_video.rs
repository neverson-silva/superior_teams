//! Retained Core Video frame resources shared by native macOS producers.

use std::sync::Arc;

use objc2_core_foundation::{CFComparisonResult, CFRetained, CFString, CFStringCompareFlags};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetIOSurface, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVImageBufferColorPrimaries_DCI_P3,
    kCVImageBufferColorPrimaries_EBU_3213, kCVImageBufferColorPrimaries_ITU_R_709_2,
    kCVImageBufferColorPrimaries_ITU_R_2020, kCVImageBufferColorPrimaries_P3_D65,
    kCVImageBufferColorPrimaries_SMPTE_C, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_ITU_R_709_2, kCVImageBufferTransferFunction_ITU_R_2020,
    kCVImageBufferTransferFunction_ITU_R_2100_HLG, kCVImageBufferTransferFunction_Linear,
    kCVImageBufferTransferFunction_SMPTE_240M_1995, kCVImageBufferTransferFunction_SMPTE_ST_428_1,
    kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, kCVImageBufferTransferFunction_sRGB,
    kCVImageBufferTransferFunctionKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrix_ITU_R_2020,
    kCVImageBufferYCbCrMatrixKey, kCVPixelFormatType_32ARGB, kCVPixelFormatType_32BGRA,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_422YpCbCr8_yuvs,
};
// Core Video marks this legacy transfer constant deprecated, but buffers
// produced by older media pipelines may still carry it.
#[allow(deprecated)]
use objc2_core_video::kCVImageBufferTransferFunction_EBU_3213;
use superiorteams_media_application::ports::video_io::{
    MAX_VIDEO_PREVIEW_PIXELS, VideoIoError, VideoPreviewFrame, VideoPreviewPixelFormat,
    video_preview_pixels,
};
use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, Colorimetry, FrameTransform, MatrixCoefficients,
    NativeFrameResource, NativeResourceKind, PixelFormat, TransferFunction, VideoFormat,
    VideoFrame, VideoFrameError, VideoFrameMetadata, VideoPlaneLayout,
};

/// Read-only retained Core Video surface carried by a native video frame.
///
/// The source label and identity describe the producer (camera, display, or
/// decoder). Access lends the native handle only for the duration of an
/// operation; CPU mapping and mutation are intentionally not exposed.
pub struct MacCoreVideoPixelBuffer {
    pixel_buffer: CFRetained<CVPixelBuffer>,
    source_name: String,
    device_identity: String,
    iosurface_backed: bool,
    frame_transform: Option<FrameTransform>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacCoreVideoFrameError {
    UnsupportedOrInvalidPixelBuffer,
    InvalidFrameMetadata(VideoFrameError),
}

/// Wrap an owned Core Video pixel buffer as an engine frame without mapping
/// or copying its pixel planes to CPU memory.
pub fn wrap_core_video_pixel_buffer(
    pixel_buffer: CFRetained<CVPixelBuffer>,
    source_name: &str,
    device_identity: &str,
    sequence: u64,
    timestamp_ns: u64,
) -> Result<VideoFrame, MacCoreVideoFrameError> {
    // This API receives an already-resolved monotonic timestamp, so use an
    // invalid CMTime and let the existing metadata path preserve timestamp_ns
    // through its arrival-time fallback.
    // SAFETY: kCMTimeInvalid is an immutable Core Media constant.
    let presentation_time = unsafe { objc2_core_media::kCMTimeInvalid };
    let (metadata, resource) = frame_from_pixel_buffer(
        pixel_buffer,
        source_name,
        device_identity,
        sequence,
        presentation_time,
        u128::from(timestamp_ns),
    )
    .map_err(|()| MacCoreVideoFrameError::UnsupportedOrInvalidPixelBuffer)?;
    VideoFrame::from_native(metadata, resource)
        .map_err(MacCoreVideoFrameError::InvalidFrameMetadata)
}

// SAFETY: Core Video buffers are immutable after delivery. The only access API
// lends a reference for read-only native import/encode operations.
unsafe impl Send for MacCoreVideoPixelBuffer {}

// SAFETY: As with Send, consumers only receive shared immutable access and
// must synchronize GPU/codec work through their own native queues.
unsafe impl Sync for MacCoreVideoPixelBuffer {}

impl MacCoreVideoPixelBuffer {
    /// Whether Core Video reports a shared IOSurface as the backing storage.
    /// This is required by the strict Metal import and native encoder paths;
    /// it does not prove that a framework or driver performs no internal copy.
    pub fn is_iosurface_backed(&self) -> bool {
        self.iosurface_backed
    }

    #[allow(clippy::needless_lifetimes)]
    pub fn with_pixel_buffer<R>(
        &self,
        operation: impl for<'a> FnOnce(&'a CVPixelBuffer) -> R,
    ) -> R {
        operation(&self.pixel_buffer)
    }

    /// Copies the small set of native capture formats needed by the current
    /// WebView presentation boundary. The encoder path never calls this method
    /// and keeps its CVPixelBuffer/IOSurface intact.
    pub fn copy_for_preview(&self, frame: &VideoFrame) -> Result<VideoPreviewFrame, VideoIoError> {
        let format = frame.metadata().format.pixel_format;
        if !matches!(format, PixelFormat::Nv12 | PixelFormat::Bgra8) {
            return Err(VideoIoError::Unavailable(
                "WebView preview for this native pixel format",
            ));
        }
        let width = frame.metadata().format.width;
        let height = frame.metadata().format.height;
        if width == 0 || height == 0 {
            return Err(VideoIoError::InvalidRequest(
                "preview dimensions must be positive".into(),
            ));
        }
        let pixel_count = video_preview_pixels(width, height).ok_or_else(|| {
            VideoIoError::InvalidRequest(format!(
                "preview dimensions {width}x{height} exceed the {MAX_VIDEO_PREVIEW_PIXELS} pixel preview limit"
            ))
        })?;
        let width_usize = usize::try_from(width)
            .map_err(|_| VideoIoError::InvalidRequest("preview dimensions overflow".into()))?;
        let height_usize = usize::try_from(height)
            .map_err(|_| VideoIoError::InvalidRequest("preview dimensions overflow".into()))?;
        let status = unsafe {
            CVPixelBufferLockBaseAddress(&self.pixel_buffer, CVPixelBufferLockFlags::ReadOnly)
        };
        if status != 0 {
            return Err(VideoIoError::Adapter(format!(
                "Core Video could not lock preview pixels (status {status})"
            )));
        }
        let _lock =
            PixelBufferBaseAddressLock(&self.pixel_buffer, CVPixelBufferLockFlags::ReadOnly);
        if CVPixelBufferGetWidth(&self.pixel_buffer) < width_usize
            || CVPixelBufferGetHeight(&self.pixel_buffer) < height_usize
        {
            return Err(VideoIoError::Adapter(
                "Core Video preview surface is smaller than its frame dimensions".into(),
            ));
        }
        match format {
            PixelFormat::Bgra8 => {
                let row_bytes = width_usize.checked_mul(4).ok_or_else(|| {
                    VideoIoError::InvalidRequest("preview dimensions overflow".into())
                })?;
                let total_bytes = pixel_count.checked_mul(4).ok_or_else(|| {
                    VideoIoError::InvalidRequest("preview dimensions overflow".into())
                })?;
                let stride = CVPixelBufferGetBytesPerRow(&self.pixel_buffer);
                if stride < row_bytes {
                    return Err(VideoIoError::Adapter(
                        "Core Video BGRA preview stride is shorter than its row".into(),
                    ));
                }
                let last_row_end = height_usize
                    .checked_sub(1)
                    .and_then(|last_row| last_row.checked_mul(stride))
                    .and_then(|offset| offset.checked_add(row_bytes))
                    .filter(|end| *end <= isize::MAX as usize);
                if last_row_end.is_none() {
                    return Err(VideoIoError::Adapter(
                        "Core Video BGRA preview stride overflowed".into(),
                    ));
                }
                let base = CVPixelBufferGetBaseAddress(&self.pixel_buffer).cast::<u8>();
                if base.is_null() {
                    return Err(VideoIoError::Adapter(
                        "Core Video returned no BGRA preview address".into(),
                    ));
                }
                let mut pixels = Vec::with_capacity(total_bytes);
                for row in 0..height_usize {
                    let source =
                        unsafe { std::slice::from_raw_parts(base.add(row * stride), row_bytes) };
                    pixels.extend_from_slice(source);
                }
                Ok(VideoPreviewFrame {
                    format: VideoPreviewPixelFormat::Bgra8,
                    width,
                    height,
                    chroma_width: 0,
                    chroma_height: 0,
                    pixels,
                })
            }
            PixelFormat::Nv12 => {
                if CVPixelBufferGetPlaneCount(&self.pixel_buffer) < 2 {
                    return Err(VideoIoError::Adapter(
                        "Core Video NV12 preview surface is missing chroma plane".into(),
                    ));
                }
                let chroma_width = width_usize.div_ceil(2);
                let chroma_height = height_usize.div_ceil(2);
                let chroma_row_bytes = chroma_width.checked_mul(2).ok_or_else(|| {
                    VideoIoError::InvalidRequest("preview dimensions overflow".into())
                })?;
                if CVPixelBufferGetHeightOfPlane(&self.pixel_buffer, 0) < height_usize
                    || CVPixelBufferGetHeightOfPlane(&self.pixel_buffer, 1) < chroma_height
                {
                    return Err(VideoIoError::Adapter(
                        "Core Video NV12 preview plane height is shorter than its frame".into(),
                    ));
                }
                let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(&self.pixel_buffer, 0);
                let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(&self.pixel_buffer, 1);
                if luma_stride < width_usize || chroma_stride < chroma_row_bytes {
                    return Err(VideoIoError::Adapter(
                        "Core Video NV12 preview plane stride is shorter than its row".into(),
                    ));
                }
                let luma_last_end = height_usize
                    .checked_sub(1)
                    .and_then(|last_row| last_row.checked_mul(luma_stride))
                    .and_then(|offset| offset.checked_add(width_usize))
                    .filter(|end| *end <= isize::MAX as usize);
                let chroma_last_end = chroma_height
                    .checked_sub(1)
                    .and_then(|last_row| last_row.checked_mul(chroma_stride))
                    .and_then(|offset| offset.checked_add(chroma_row_bytes))
                    .filter(|end| *end <= isize::MAX as usize);
                if luma_last_end.is_none() || chroma_last_end.is_none() {
                    return Err(VideoIoError::Adapter(
                        "Core Video NV12 preview plane stride overflowed".into(),
                    ));
                }
                let luma = CVPixelBufferGetBaseAddressOfPlane(&self.pixel_buffer, 0).cast::<u8>();
                let chroma = CVPixelBufferGetBaseAddressOfPlane(&self.pixel_buffer, 1).cast::<u8>();
                if luma.is_null() || chroma.is_null() {
                    return Err(VideoIoError::Adapter(
                        "Core Video returned an empty NV12 preview plane".into(),
                    ));
                }
                let luma_len = pixel_count;
                let chroma_len = chroma_width.checked_mul(chroma_height).ok_or_else(|| {
                    VideoIoError::InvalidRequest("preview dimensions overflow".into())
                })?;
                let total_len = chroma_len
                    .checked_mul(2)
                    .and_then(|chroma_bytes| luma_len.checked_add(chroma_bytes))
                    .ok_or_else(|| {
                        VideoIoError::InvalidRequest("preview dimensions overflow".into())
                    })?;
                let mut pixels = vec![0_u8; total_len];
                for row in 0..height_usize {
                    let source = unsafe {
                        std::slice::from_raw_parts(luma.add(row * luma_stride), width_usize)
                    };
                    let dst_start = row * width_usize;
                    pixels[dst_start..dst_start + width_usize].copy_from_slice(source);
                }
                let (_, chroma_dst) = pixels.split_at_mut(luma_len);
                let (u_plane, v_plane) = chroma_dst.split_at_mut(chroma_len);
                for row in 0..chroma_height {
                    let source = unsafe {
                        std::slice::from_raw_parts(
                            chroma.add(row * chroma_stride),
                            chroma_row_bytes,
                        )
                    };
                    let dst_row = row * chroma_width;
                    for (column, pair) in source.chunks_exact(2).enumerate() {
                        u_plane[dst_row + column] = pair[0];
                        v_plane[dst_row + column] = pair[1];
                    }
                }
                let chroma_width = u32::try_from(chroma_width).map_err(|_| {
                    VideoIoError::InvalidRequest("preview dimensions overflow".into())
                })?;
                let chroma_height = u32::try_from(chroma_height).map_err(|_| {
                    VideoIoError::InvalidRequest("preview dimensions overflow".into())
                })?;
                Ok(VideoPreviewFrame {
                    format: VideoPreviewPixelFormat::I420,
                    width,
                    height,
                    chroma_width,
                    chroma_height,
                    pixels,
                })
            }
            _ => unreachable!(),
        }
    }
}

struct PixelBufferBaseAddressLock<'a>(&'a CVPixelBuffer, CVPixelBufferLockFlags);

impl Drop for PixelBufferBaseAddressLock<'_> {
    fn drop(&mut self) {
        unsafe {
            CVPixelBufferUnlockBaseAddress(self.0, self.1);
        }
    }
}

impl NativeFrameResource for MacCoreVideoPixelBuffer {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::GpuSurface
    }

    fn device_identity(&self) -> Option<&str> {
        Some(&self.device_identity)
    }

    fn debug_label(&self) -> &str {
        &self.source_name
    }

    fn frame_transform(&self) -> Option<FrameTransform> {
        self.frame_transform
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub(super) fn frame_from_pixel_buffer(
    pixel_buffer: CFRetained<CVPixelBuffer>,
    source_name: &str,
    device_identity: &str,
    sequence: u64,
    presentation_time: CMTime,
    arrival_time_ns: u128,
) -> Result<(VideoFrameMetadata, Arc<dyn NativeFrameResource>), ()> {
    frame_from_pixel_buffer_with_transform(
        pixel_buffer,
        source_name,
        device_identity,
        sequence,
        presentation_time,
        arrival_time_ns,
        None,
    )
}

pub(super) fn frame_from_pixel_buffer_with_transform(
    pixel_buffer: CFRetained<CVPixelBuffer>,
    source_name: &str,
    device_identity: &str,
    sequence: u64,
    presentation_time: CMTime,
    arrival_time_ns: u128,
    frame_transform: Option<FrameTransform>,
) -> Result<(VideoFrameMetadata, Arc<dyn NativeFrameResource>), ()> {
    let width = u32::try_from(CVPixelBufferGetWidth(&pixel_buffer)).map_err(|_| ())?;
    let height = u32::try_from(CVPixelBufferGetHeight(&pixel_buffer)).map_err(|_| ())?;
    let raw_pixel_format = CVPixelBufferGetPixelFormatType(&pixel_buffer);
    let iosurface_backed = CVPixelBufferGetIOSurface(Some(&pixel_buffer)).is_some();
    #[allow(non_upper_case_globals)]
    let (pixel_format, bit_depth, range) = match raw_pixel_format {
        // AVFoundation's macOS RGB output format is 32ARGB. On little-endian
        // Macs its packed bytes are BGRA, the layout consumed by Metal import.
        kCVPixelFormatType_32ARGB => (PixelFormat::Bgra8, 8, ColorRange::Full),
        kCVPixelFormatType_32BGRA => (PixelFormat::Bgra8, 8, ColorRange::Full),
        kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange => {
            (PixelFormat::Nv12, 8, ColorRange::Limited)
        }
        kCVPixelFormatType_420YpCbCr8BiPlanarFullRange => (PixelFormat::Nv12, 8, ColorRange::Full),
        kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange => {
            (PixelFormat::P010, 10, ColorRange::Limited)
        }
        kCVPixelFormatType_420YpCbCr10BiPlanarFullRange => {
            (PixelFormat::P010, 10, ColorRange::Full)
        }
        kCVPixelFormatType_422YpCbCr8_yuvs => (PixelFormat::Yuyv, 8, ColorRange::Limited),
        objc2_core_video::kCVPixelFormatType_OneComponent8 => {
            (PixelFormat::Gray8, 8, ColorRange::Full)
        }
        _ => return Err(()),
    };
    let plane_count = CVPixelBufferGetPlaneCount(&pixel_buffer);
    let planes = if plane_count == 0 {
        vec![VideoPlaneLayout {
            offset: None,
            row_stride: CVPixelBufferGetBytesPerRow(&pixel_buffer),
            rows: height as usize,
        }]
    } else {
        (0..plane_count)
            .map(|index| VideoPlaneLayout {
                offset: None,
                row_stride: CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, index),
                rows: CVPixelBufferGetHeightOfPlane(&pixel_buffer, index),
            })
            .collect()
    };
    let timestamp_ns = if presentation_time.timescale > 0 && presentation_time.value >= 0 {
        (i128::from(presentation_time.value)
            .saturating_mul(1_000_000_000)
            .checked_div(i128::from(presentation_time.timescale)))
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or_else(|| u64::try_from(arrival_time_ns).unwrap_or(u64::MAX))
    } else {
        u64::try_from(arrival_time_ns).unwrap_or(u64::MAX)
    };
    let metadata = VideoFrameMetadata {
        sequence,
        timestamp_ns,
        clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
        format: VideoFormat {
            pixel_format,
            width,
            height,
            planes,
            colorimetry: pixel_buffer_colorimetry(&pixel_buffer, pixel_format, range),
            bit_depth,
        },
    };
    let resource = Arc::new(MacCoreVideoPixelBuffer {
        pixel_buffer,
        source_name: source_name.to_owned(),
        device_identity: device_identity.to_owned(),
        iosurface_backed,
        frame_transform,
    });
    Ok((metadata, resource))
}

fn pixel_buffer_colorimetry(
    pixel_buffer: &CVPixelBuffer,
    pixel_format: PixelFormat,
    range: ColorRange,
) -> Colorimetry {
    // SAFETY: These immutable Core Video framework constants have process
    // lifetime and are documented attachment keys and values.
    let primaries = unsafe {
        attachment_value(
            pixel_buffer,
            kCVImageBufferColorPrimariesKey,
            [
                (
                    kCVImageBufferColorPrimaries_ITU_R_709_2,
                    ColorPrimaries::Bt709,
                ),
                (
                    kCVImageBufferColorPrimaries_ITU_R_2020,
                    ColorPrimaries::Bt2020,
                ),
                (
                    kCVImageBufferColorPrimaries_EBU_3213,
                    ColorPrimaries::Ebu3213,
                ),
                (kCVImageBufferColorPrimaries_SMPTE_C, ColorPrimaries::SmpteC),
                (kCVImageBufferColorPrimaries_DCI_P3, ColorPrimaries::DciP3),
                (
                    kCVImageBufferColorPrimaries_P3_D65,
                    ColorPrimaries::DisplayP3,
                ),
            ],
        )
    };
    // SAFETY: Same immutable, process-lifetime Core Video constants as above.
    #[allow(deprecated)]
    let transfer = unsafe {
        attachment_value(
            pixel_buffer,
            kCVImageBufferTransferFunctionKey,
            [
                (kCVImageBufferTransferFunction_sRGB, TransferFunction::Srgb),
                (
                    kCVImageBufferTransferFunction_ITU_R_709_2,
                    TransferFunction::Bt709,
                ),
                (
                    kCVImageBufferTransferFunction_ITU_R_2020,
                    TransferFunction::Bt2020,
                ),
                (
                    kCVImageBufferTransferFunction_SMPTE_240M_1995,
                    TransferFunction::Smpte240M,
                ),
                (
                    kCVImageBufferTransferFunction_EBU_3213,
                    TransferFunction::Ebu3213,
                ),
                (
                    kCVImageBufferTransferFunction_SMPTE_ST_428_1,
                    TransferFunction::Smpte428,
                ),
                (
                    kCVImageBufferTransferFunction_Linear,
                    TransferFunction::Linear,
                ),
                (
                    kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
                    TransferFunction::Pq,
                ),
                (
                    kCVImageBufferTransferFunction_ITU_R_2100_HLG,
                    TransferFunction::Hlg,
                ),
            ],
        )
    };
    // SAFETY: Same immutable, process-lifetime Core Video constants as above.
    let matrix = unsafe {
        if pixel_format == PixelFormat::Bgra8 {
            MatrixCoefficients::Identity
        } else {
            attachment_value(
                pixel_buffer,
                kCVImageBufferYCbCrMatrixKey,
                [
                    (
                        kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                        MatrixCoefficients::Bt601,
                    ),
                    (
                        kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                        MatrixCoefficients::Bt709,
                    ),
                    (
                        kCVImageBufferYCbCrMatrix_ITU_R_2020,
                        MatrixCoefficients::Bt2020,
                    ),
                ],
            )
            .unwrap_or(MatrixCoefficients::Unknown)
        }
    };
    Colorimetry {
        primaries: primaries.unwrap_or(ColorPrimaries::Unknown),
        transfer: transfer.unwrap_or(TransferFunction::Unknown),
        matrix,
        range,
    }
}

fn attachment_value<T: Copy, const N: usize>(
    pixel_buffer: &CVPixelBuffer,
    key: &'static CFString,
    values: [(&'static CFString, T); N],
) -> Option<T> {
    // SAFETY: Core Video permits a null attachment-mode output pointer. The
    // returned retained CF object is checked to be a string before comparing.
    let attachment = unsafe { pixel_buffer.attachment(key, std::ptr::null_mut())? }
        .downcast::<CFString>()
        .ok()?;
    values.into_iter().find_map(|(value, mapped)| {
        (attachment.compare(Some(value), CFStringCompareFlags(0)) == CFComparisonResult(0))
            .then_some(mapped)
    })
}
