//! Linux capture-frame bridge for mapped V4L2 and PipeWire buffers.
//!
//! PipeWire Portal streams and V4L2 MMAP frames can retain native producer
//! storage instead of carrying CPU bytes in `VideoFrame`. Effects need a
//! mutable CPU view today, so this adapter copies mapped planes on the video
//! consumer thread and keeps their stride and color metadata intact. Packed
//! DMA-BUF-only frames use the platform's Vulkan conversion route before the
//! explicit CPU readback required by the current effect pipeline.

use std::sync::Arc;

use superiorteams_media_application::NativeFrameProcessingPort;
use superiorteams_media_core::frame::{VideoFrame, VideoFrameMetadata, VideoPlaneLayout};
use superiorteams_media_core::processing::ProcessorError;
use superiorteams_media_platform::{
    LinuxPipeWireNativeVideoFrame, LinuxPortalNativeVideoFrame, LinuxV4l2NativeVideoFrame,
    LinuxVulkanDmaBufImporter,
};

type MappedPlane<'a> = (&'a [u8], usize);

/// Converts a mapped Linux V4L2/PipeWire native frame into an owned CPU frame.
/// CPU-backed frames pass through unchanged. Unmapped packed DMA-BUFs are
/// converted by Vulkan, then read back at the CPU-only effects boundary.
pub fn materialize_mapped_frame(
    frame: VideoFrame,
    importer: &LinuxVulkanDmaBufImporter,
) -> Result<VideoFrame, ProcessorError> {
    materialize_mapped_frame_with_fallback(frame, |frame| {
        let submission = importer
            .submit_native_frame_processing(frame)
            .map_err(ProcessorError::UnsupportedFormat)?;
        if submission.frame.cpu_bytes().is_some() {
            Ok(submission.frame)
        } else {
            importer
                .readback_video_frame(&submission.frame)
                .map_err(ProcessorError::ProcessingFailed)
        }
    })
}

/// Makes the mapped-frame path testable without a physical Vulkan device and
/// lets callers supply an alternate native processing route.
pub fn materialize_mapped_frame_with_fallback(
    frame: VideoFrame,
    native_fallback: impl FnOnce(&VideoFrame) -> Result<VideoFrame, ProcessorError>,
) -> Result<VideoFrame, ProcessorError> {
    if frame.cpu_bytes().is_some() {
        return Ok(frame);
    }

    let resource = frame.native_resource().ok_or_else(|| {
        ProcessorError::UnsupportedFormat("video frame has no readable storage".into())
    })?;
    let native = resource.as_any();
    let planes = if let Some(frame) = native.downcast_ref::<LinuxPipeWireNativeVideoFrame>() {
        collect_mapped_planes(
            frame.plane_count(),
            "PipeWire",
            |index| frame.plane_bytes(index),
            |index| frame.plane_row_stride(index),
        )?
    } else if let Some(frame) = native.downcast_ref::<LinuxPortalNativeVideoFrame>() {
        collect_mapped_planes(
            frame.plane_count(),
            "XDG Portal",
            |index| frame.plane_bytes(index),
            |index| frame.plane_row_stride(index),
        )?
    } else if let Some(frame) = native.downcast_ref::<LinuxV4l2NativeVideoFrame>() {
        collect_mapped_planes(
            frame.plane_count(),
            "V4L2",
            |index| frame.plane_bytes(index),
            |index| frame.plane_row_stride(index),
        )?
    } else {
        None
    };

    match planes {
        Some(planes) => copy_mapped_planes_to_cpu(frame.metadata().clone(), &planes),
        None => native_fallback(&frame),
    }
}

fn collect_mapped_planes<'a>(
    plane_count: usize,
    source: &'static str,
    mut plane_bytes: impl FnMut(usize) -> Option<&'a [u8]>,
    mut plane_row_stride: impl FnMut(usize) -> Option<usize>,
) -> Result<Option<Vec<MappedPlane<'a>>>, ProcessorError> {
    let mut planes = Vec::with_capacity(plane_count);
    for index in 0..plane_count {
        let Some(bytes) = plane_bytes(index) else {
            return Ok(None);
        };
        let stride = plane_row_stride(index).ok_or_else(|| invalid_plane_error(source, index))?;
        planes.push((bytes, stride));
    }
    Ok(Some(planes))
}

/// Copies mapped native planes into a valid CPU-backed frame. This function is
/// public so Linux adapters can use the same checked layout conversion.
pub fn copy_mapped_planes_to_cpu(
    mut metadata: VideoFrameMetadata,
    planes: &[(&[u8], usize)],
) -> Result<VideoFrame, ProcessorError> {
    if planes.len() != metadata.format.planes.len() {
        return Err(ProcessorError::InvalidFormat(format!(
            "native frame has {} mapped planes but its format describes {}",
            planes.len(),
            metadata.format.planes.len()
        )));
    }

    let mut output = Vec::new();
    let mut layouts = Vec::with_capacity(planes.len());
    for (index, ((source, stride), original)) in
        planes.iter().zip(metadata.format.planes.iter()).enumerate()
    {
        if *stride < minimum_row_bytes(&metadata, index) {
            return Err(ProcessorError::InvalidFormat(format!(
                "native plane {index} stride {stride} is smaller than the pixel row"
            )));
        }
        let rows = original.rows;
        let plane_len = stride.checked_mul(rows).ok_or_else(|| {
            ProcessorError::InvalidFormat(format!("native plane {index} size overflow"))
        })?;
        if source.len() < plane_len {
            return Err(ProcessorError::InvalidFormat(format!(
                "native plane {index} contains {} bytes but needs {plane_len}",
                source.len()
            )));
        }
        let offset = output.len();
        output.try_reserve(plane_len).map_err(|_| {
            ProcessorError::ProcessingFailed("video frame allocation failed".into())
        })?;
        output.extend_from_slice(&source[..plane_len]);
        layouts.push(VideoPlaneLayout {
            offset: Some(offset),
            row_stride: *stride,
            rows,
        });
    }

    metadata.format.planes = layouts;
    VideoFrame::from_cpu(metadata, Arc::<[u8]>::from(output)).map_err(|error| {
        ProcessorError::InvalidFormat(format!("mapped Linux frame layout is invalid: {error}"))
    })
}

fn minimum_row_bytes(metadata: &VideoFrameMetadata, plane: usize) -> usize {
    let width = metadata.format.width as usize;
    match (metadata.format.pixel_format, plane) {
        (
            superiorteams_media_core::frame::PixelFormat::Rgba8
            | superiorteams_media_core::frame::PixelFormat::Bgra8,
            0,
        ) => width.saturating_mul(4),
        (superiorteams_media_core::frame::PixelFormat::Rgba16Float, 0) => width.saturating_mul(8),
        (superiorteams_media_core::frame::PixelFormat::Yuyv, 0) => width.saturating_mul(2),
        (superiorteams_media_core::frame::PixelFormat::P010, 0 | 1) => width.saturating_mul(2),
        (superiorteams_media_core::frame::PixelFormat::Nv12, 0 | 1)
        | (superiorteams_media_core::frame::PixelFormat::Gray8, 0) => width,
        _ => usize::MAX,
    }
}

fn invalid_plane_error(source: &str, index: usize) -> ProcessorError {
    ProcessorError::InvalidFormat(format!(
        "{source} frame plane {index} has no negotiated row stride"
    ))
}
