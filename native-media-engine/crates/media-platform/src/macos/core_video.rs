//! Retained Core Video frame resources shared by native macOS producers.

use std::sync::Arc;

use objc2_core_foundation::{CFComparisonResult, CFRetained, CFString, CFStringCompareFlags};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBytesPerRow, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetIOSurface,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth,
    kCVImageBufferColorPrimaries_DCI_P3, kCVImageBufferColorPrimaries_EBU_3213,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferColorPrimaries_ITU_R_2020,
    kCVImageBufferColorPrimaries_P3_D65, kCVImageBufferColorPrimaries_SMPTE_C,
    kCVImageBufferColorPrimariesKey, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferTransferFunction_ITU_R_2020, kCVImageBufferTransferFunction_ITU_R_2100_HLG,
    kCVImageBufferTransferFunction_Linear, kCVImageBufferTransferFunction_SMPTE_240M_1995,
    kCVImageBufferTransferFunction_SMPTE_ST_428_1, kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
    kCVImageBufferTransferFunction_sRGB, kCVImageBufferTransferFunctionKey,
    kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVImageBufferYCbCrMatrix_ITU_R_709_2,
    kCVImageBufferYCbCrMatrix_ITU_R_2020, kCVImageBufferYCbCrMatrixKey, kCVPixelFormatType_32ARGB,
    kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_422YpCbCr8_yuvs,
};
// Core Video marks this legacy transfer constant deprecated, but buffers
// produced by older media pipelines may still carry it.
#[allow(deprecated)]
use objc2_core_video::kCVImageBufferTransferFunction_EBU_3213;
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
