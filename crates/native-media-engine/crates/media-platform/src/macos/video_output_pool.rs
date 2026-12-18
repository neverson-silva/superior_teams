//! Bounded Core Video surfaces for GPU-produced frames that will be encoded.

use std::{fmt, ptr::NonNull};

use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferPool, kCVImageBufferColorPrimaries_DCI_P3,
    kCVImageBufferColorPrimaries_EBU_3213, kCVImageBufferColorPrimaries_ITU_R_709_2,
    kCVImageBufferColorPrimaries_ITU_R_2020, kCVImageBufferColorPrimaries_P3_D65,
    kCVImageBufferColorPrimaries_SMPTE_C, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_ITU_R_709_2, kCVImageBufferTransferFunction_ITU_R_2020,
    kCVImageBufferTransferFunction_ITU_R_2100_HLG, kCVImageBufferTransferFunction_Linear,
    kCVImageBufferTransferFunction_SMPTE_240M_1995, kCVImageBufferTransferFunction_SMPTE_ST_428_1,
    kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, kCVImageBufferTransferFunction_sRGB,
    kCVImageBufferTransferFunctionKey, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferPoolAllocationThresholdKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};
use superiorteams_media_core::frame::{ColorPrimaries, Colorimetry, TransferFunction, VideoFrame};

use super::core_video::{MacCoreVideoFrameError, wrap_core_video_pixel_buffer};

/// Reusable, IOSurface-backed BGRA buffers for Metal compute output and direct
/// VideoToolbox input. The allocation threshold bounds outstanding frames.
pub struct MacCoreVideoOutputPool {
    pool: CFRetained<CVPixelBufferPool>,
    auxiliary_attributes: CFRetained<CFDictionary>,
    width: u32,
    height: u32,
    maximum_buffers: usize,
}

impl MacCoreVideoOutputPool {
    pub(crate) fn new_bgra(
        width: u32,
        height: u32,
        maximum_buffers: usize,
    ) -> Result<Self, MacCoreVideoOutputPoolError> {
        if width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || maximum_buffers == 0
            || maximum_buffers > i32::MAX as usize
        {
            return Err(MacCoreVideoOutputPoolError::InvalidConfiguration);
        }
        let width_number = CFNumber::new_i32(width as i32);
        let height_number = CFNumber::new_i32(height as i32);
        let format_number = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
        let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
        let attributes = CFMutableDictionary::<CFString, CFType>::with_capacity(5);
        // SAFETY: Core Video expects CFNumber/CFBoolean/CFDictionary values
        // for these documented pixel-buffer attribute keys.
        let attributes = unsafe {
            attributes.set(kCVPixelBufferWidthKey, &width_number);
            attributes.set(kCVPixelBufferHeightKey, &height_number);
            attributes.set(kCVPixelBufferPixelFormatTypeKey, &format_number);
            attributes.set(kCVPixelBufferMetalCompatibilityKey, CFBoolean::new(true));
            attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &iosurface_properties);
            CFRetained::cast_unchecked::<CFDictionary>(attributes)
        };
        let mut raw_pool = std::ptr::null_mut();
        // SAFETY: The attributes have the documented Core Video types and the
        // output pointer remains valid for the create call.
        let status = unsafe {
            CVPixelBufferPool::create(None, None, Some(&attributes), NonNull::from(&mut raw_pool))
        };
        if status != kCVReturnSuccess {
            return Err(MacCoreVideoOutputPoolError::PoolCreate(status));
        }
        let raw_pool =
            NonNull::new(raw_pool).ok_or(MacCoreVideoOutputPoolError::PoolReturnedNull)?;
        // SAFETY: Core Video returned a +1 retained pool on success.
        let pool = unsafe { CFRetained::<CVPixelBufferPool>::from_raw(raw_pool) };
        Self::from_video_toolbox_pool(pool, width, height, maximum_buffers)
    }

    pub(crate) fn from_video_toolbox_pool(
        pool: CFRetained<CVPixelBufferPool>,
        width: u32,
        height: u32,
        maximum_buffers: usize,
    ) -> Result<Self, MacCoreVideoOutputPoolError> {
        if width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || maximum_buffers == 0
            || maximum_buffers > i32::MAX as usize
        {
            return Err(MacCoreVideoOutputPoolError::InvalidConfiguration);
        }

        let threshold = CFNumber::new_i32(maximum_buffers as i32);
        let attributes = CFMutableDictionary::<CFString, CFType>::with_capacity(1);
        // SAFETY: Core Video expects a CFNumber allocation threshold. This
        // privately owned dictionary stays immutable throughout the session.
        let auxiliary_attributes = unsafe {
            attributes.set(kCVPixelBufferPoolAllocationThresholdKey, &threshold);
            CFRetained::cast_unchecked::<CFDictionary>(attributes)
        };
        Ok(Self {
            pool,
            auxiliary_attributes,
            width,
            height,
            maximum_buffers,
        })
    }

    /// Allocate a retained native frame, failing instead of growing beyond the
    /// configured pool threshold when the encoder/GPU still owns every slot.
    pub fn create_frame(
        &self,
        sequence: u64,
        timestamp_ns: u64,
    ) -> Result<VideoFrame, MacCoreVideoOutputPoolError> {
        self.create_frame_with_colorimetry(sequence, timestamp_ns, Colorimetry::default())
    }

    pub fn create_frame_with_colorimetry(
        &self,
        sequence: u64,
        timestamp_ns: u64,
        colorimetry: Colorimetry,
    ) -> Result<VideoFrame, MacCoreVideoOutputPoolError> {
        let mut raw_buffer = std::ptr::null_mut();
        // SAFETY: The pool, auxiliary dictionary, and output slot are live for
        // the duration of allocation. The threshold bounds pool growth.
        let status = unsafe {
            CVPixelBufferPool::create_pixel_buffer_with_aux_attributes(
                None,
                &self.pool,
                Some(&self.auxiliary_attributes),
                NonNull::from(&mut raw_buffer),
            )
        };
        if status != kCVReturnSuccess {
            return Err(MacCoreVideoOutputPoolError::BufferAllocation(status));
        }
        let raw_buffer =
            NonNull::new(raw_buffer).ok_or(MacCoreVideoOutputPoolError::BufferReturnedNull)?;
        // SAFETY: CVPixelBufferPoolCreatePixelBufferWithAuxAttributes returns
        // a +1 retained pixel buffer.
        let pixel_buffer = unsafe { CFRetained::<CVPixelBuffer>::from_raw(raw_buffer) };
        attach_color_metadata(&pixel_buffer, colorimetry);
        wrap_core_video_pixel_buffer(
            pixel_buffer,
            "metal-output",
            "core-video-output-pool",
            sequence,
            timestamp_ns,
        )
        .map_err(MacCoreVideoOutputPoolError::InvalidFrame)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn maximum_buffers(&self) -> usize {
        self.maximum_buffers
    }
}

fn attach_color_metadata(pixel_buffer: &CVPixelBuffer, colorimetry: Colorimetry) {
    let (primaries_key, primaries_value) = unsafe {
        let value = match colorimetry.primaries {
            ColorPrimaries::Bt709 => Some(kCVImageBufferColorPrimaries_ITU_R_709_2),
            ColorPrimaries::Bt2020 => Some(kCVImageBufferColorPrimaries_ITU_R_2020),
            ColorPrimaries::Ebu3213 => Some(kCVImageBufferColorPrimaries_EBU_3213),
            ColorPrimaries::SmpteC => Some(kCVImageBufferColorPrimaries_SMPTE_C),
            ColorPrimaries::DciP3 => Some(kCVImageBufferColorPrimaries_DCI_P3),
            ColorPrimaries::DisplayP3 => Some(kCVImageBufferColorPrimaries_P3_D65),
            ColorPrimaries::Bt601 | ColorPrimaries::Unknown => None,
        };
        (kCVImageBufferColorPrimariesKey, value)
    };
    if let Some(value) = primaries_value {
        // SAFETY: Values are the documented Core Video string constants for
        // this attachment key.
        unsafe {
            pixel_buffer.set_attachment(primaries_key, value, CVAttachmentMode::ShouldPropagate)
        };
    }

    let (transfer_key, transfer_value) = unsafe {
        let value = match colorimetry.transfer {
            TransferFunction::Srgb => Some(kCVImageBufferTransferFunction_sRGB),
            TransferFunction::Bt709 => Some(kCVImageBufferTransferFunction_ITU_R_709_2),
            TransferFunction::Bt2020 => Some(kCVImageBufferTransferFunction_ITU_R_2020),
            TransferFunction::Smpte240M => Some(kCVImageBufferTransferFunction_SMPTE_240M_1995),
            TransferFunction::Smpte428 => Some(kCVImageBufferTransferFunction_SMPTE_ST_428_1),
            TransferFunction::Linear => Some(kCVImageBufferTransferFunction_Linear),
            TransferFunction::Pq => Some(kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ),
            TransferFunction::Hlg => Some(kCVImageBufferTransferFunction_ITU_R_2100_HLG),
            TransferFunction::Ebu3213 | TransferFunction::Bt1886 | TransferFunction::Unknown => {
                None
            }
        };
        (kCVImageBufferTransferFunctionKey, value)
    };
    if let Some(value) = transfer_value {
        // SAFETY: Values are the documented Core Video string constants for
        // this attachment key.
        unsafe {
            pixel_buffer.set_attachment(transfer_key, value, CVAttachmentMode::ShouldPropagate)
        };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacCoreVideoOutputPoolError {
    InvalidConfiguration,
    PoolCreate(i32),
    PoolReturnedNull,
    BufferAllocation(i32),
    BufferReturnedNull,
    InvalidFrame(MacCoreVideoFrameError),
}

impl fmt::Display for MacCoreVideoOutputPoolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration => {
                formatter.write_str("invalid Core Video output pool configuration")
            }
            Self::PoolCreate(status) => {
                write!(
                    formatter,
                    "Core Video pixel buffer pool creation failed ({status})"
                )
            }
            Self::PoolReturnedNull => {
                formatter.write_str("Core Video returned a null pixel buffer pool")
            }
            Self::BufferAllocation(status) => {
                write!(
                    formatter,
                    "Core Video output buffer allocation failed ({status})"
                )
            }
            Self::BufferReturnedNull => {
                formatter.write_str("Core Video returned a null output pixel buffer")
            }
            Self::InvalidFrame(error) => {
                write!(formatter, "Core Video output frame is invalid: {error:?}")
            }
        }
    }
}

impl std::error::Error for MacCoreVideoOutputPoolError {}
