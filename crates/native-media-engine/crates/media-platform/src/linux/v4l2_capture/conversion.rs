//! Lossless packing/channel conversions at the V4L2 boundary. Consumers keep
//! using the core's NV12, YUYV and BGRA layouts, independently of camera FourCC.
//! Source byte orders and planar strides follow the Linux V4L2 pixel formats.

use super::*;

#[derive(Clone, Copy)]
enum Packing {
    Planar420 {
        vu: bool,
    },
    Nv21,
    Packed422 {
        order: [usize; 4],
    },
    Rgb {
        bytes: usize,
        bgr: [usize; 3],
        alpha: Option<usize>,
    },
}

pub(super) struct RawFrameConversion {
    packing: Packing,
    source_stride: usize,
    source_bytes: usize,
    pub(super) output: VideoFormat,
}

impl RawFrameConversion {
    pub(super) fn new(
        fourcc: [u8; 4],
        width: u32,
        height: u32,
        bytes_per_line: u32,
    ) -> Result<Option<Self>, LinuxV4l2CaptureError> {
        let (packing, output_fourcc, source_bpp) = match &fourcc {
            b"YU12" | b"YV12" => (
                Packing::Planar420 {
                    vu: fourcc == *b"YV12",
                },
                *b"NV12",
                1,
            ),
            b"NV21" => (Packing::Nv21, *b"NV12", 1),
            b"UYVY" => (
                Packing::Packed422 {
                    order: [1, 0, 3, 2],
                },
                *b"YUYV",
                2,
            ),
            b"YVYU" => (
                Packing::Packed422 {
                    order: [0, 3, 2, 1],
                },
                *b"YUYV",
                2,
            ),
            b"VYUY" => (
                Packing::Packed422 {
                    order: [1, 2, 3, 0],
                },
                *b"YUYV",
                2,
            ),
            b"RGB3" => (
                Packing::Rgb {
                    bytes: 3,
                    bgr: [2, 1, 0],
                    alpha: None,
                },
                *b"BGR4",
                3,
            ),
            b"BGR3" => (
                Packing::Rgb {
                    bytes: 3,
                    bgr: [0, 1, 2],
                    alpha: None,
                },
                *b"BGR4",
                3,
            ),
            b"AR24" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [0, 1, 2],
                    alpha: Some(3),
                },
                *b"BGR4",
                4,
            ),
            b"XR24" | b"BGR4" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [0, 1, 2],
                    alpha: None,
                },
                *b"BGR4",
                4,
            ),
            b"AB24" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [2, 1, 0],
                    alpha: Some(3),
                },
                *b"BGR4",
                4,
            ),
            b"XB24" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [2, 1, 0],
                    alpha: None,
                },
                *b"BGR4",
                4,
            ),
            b"RA24" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [1, 2, 3],
                    alpha: Some(0),
                },
                *b"BGR4",
                4,
            ),
            b"RX24" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [1, 2, 3],
                    alpha: None,
                },
                *b"BGR4",
                4,
            ),
            b"BA24" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [3, 2, 1],
                    alpha: Some(0),
                },
                *b"BGR4",
                4,
            ),
            b"BX24" | b"RGB4" => (
                Packing::Rgb {
                    bytes: 4,
                    bgr: [3, 2, 1],
                    alpha: None,
                },
                *b"BGR4",
                4,
            ),
            _ => return Ok(None),
        };
        let output = if matches!(packing, Packing::Rgb { .. }) {
            let stride = (width as usize)
                .checked_mul(4)
                .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
            let output = VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: stride,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            };
            output
                .validate(None)
                .map_err(LinuxV4l2CaptureError::InvalidFrameFormat)?;
            output
        } else {
            linux_v4l2_video_format(output_fourcc, width, height, 0)?
        };
        let minimum = (width as usize)
            .checked_mul(source_bpp)
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        let source_stride = if bytes_per_line == 0 {
            minimum
        } else {
            bytes_per_line as usize
        };
        if source_stride < minimum {
            return Err(LinuxV4l2CaptureError::InvalidFrameFormat(
                VideoFrameError::RowStrideTooSmall {
                    index: 0,
                    minimum,
                    actual: source_stride,
                },
            ));
        }
        // Contiguous YUV420 chroma rows have exactly half the luma stride.
        if matches!(packing, Packing::Planar420 { .. }) && !source_stride.is_multiple_of(2) {
            return Err(LinuxV4l2CaptureError::FormatNegotiation(
                "planar YUV420 requires an even luma stride".into(),
            ));
        }
        let luma_bytes = source_stride
            .checked_mul(height as usize)
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        let source_bytes = if matches!(packing, Packing::Planar420 { .. } | Packing::Nv21) {
            source_stride
                .checked_mul((height as usize).div_ceil(2))
                .and_then(|chroma| luma_bytes.checked_add(chroma))
                .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?
        } else {
            luma_bytes
        };
        Ok(Some(Self {
            packing,
            source_stride,
            source_bytes,
            output,
        }))
    }

    pub(super) fn convert_into(
        &self,
        source: &[u8],
        output: &mut Vec<u8>,
    ) -> Result<(), LinuxV4l2CaptureError> {
        if source.len() < self.source_bytes {
            return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
                required: self.source_bytes,
                actual: source.len(),
            });
        }
        let output_bytes = self
            .output
            .planes
            .iter()
            .try_fold(0_usize, |end, plane| {
                plane
                    .row_stride
                    .checked_mul(plane.rows)?
                    .checked_add(plane.offset?)
                    .map(|n| end.max(n))
            })
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        // Bound allocations even if a broken driver reports enormous geometry.
        if output_bytes > 128 * 1024 * 1024 {
            return Err(LinuxV4l2CaptureError::FormatNegotiation(
                "converted camera frame exceeds 128 MiB".into(),
            ));
        }
        output
            .try_reserve(output_bytes.saturating_sub(output.len()))
            .map_err(|error| {
                LinuxV4l2CaptureError::FormatNegotiation(format!(
                    "camera conversion allocation failed: {error}"
                ))
            })?;
        output.resize(output_bytes, 0);
        let width = self.output.width as usize;
        let height = self.output.height as usize;
        match self.packing {
            Packing::Planar420 { .. } | Packing::Nv21 => {
                let vu = matches!(self.packing, Packing::Planar420 { vu: true });
                for y in 0..height {
                    output[y * width..(y + 1) * width].copy_from_slice(
                        &source[y * self.source_stride..y * self.source_stride + width],
                    );
                }
                let luma_end = self.source_stride * height;
                let chroma_rows = height.div_ceil(2);
                let chroma_stride = self.source_stride / 2;
                for y in 0..chroma_rows {
                    for x in 0..width / 2 {
                        let dst = width * height + y * width + x * 2;
                        let (u, v) = if matches!(self.packing, Packing::Nv21) {
                            let src = luma_end + y * self.source_stride + x * 2;
                            (source[src + 1], source[src])
                        } else {
                            let first = luma_end + y * chroma_stride + x;
                            let second = first + chroma_stride * chroma_rows;
                            if vu {
                                (source[second], source[first])
                            } else {
                                (source[first], source[second])
                            }
                        };
                        output[dst] = u;
                        output[dst + 1] = v;
                    }
                }
            }
            Packing::Packed422 { order } => {
                for y in 0..height {
                    for x in 0..width / 2 {
                        let src = y * self.source_stride + x * 4;
                        let dst = y * width * 2 + x * 4;
                        for i in 0..4 {
                            output[dst + i] = source[src + order[i]];
                        }
                    }
                }
            }
            Packing::Rgb { bytes, bgr, alpha } => {
                for y in 0..height {
                    for x in 0..width {
                        let src = y * self.source_stride + x * bytes;
                        let dst = (y * width + x) * 4;
                        for i in 0..3 {
                            output[dst + i] = source[src + bgr[i]];
                        }
                        output[dst + 3] = alpha.map_or(255, |a| source[src + a]);
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) fn capture_video_format(
    fourcc: [u8; 4],
    width: u32,
    height: u32,
    stride: u32,
) -> Result<VideoFormat, LinuxV4l2CaptureError> {
    match RawFrameConversion::new(fourcc, width, height, stride)? {
        Some(conversion) => Ok(conversion.output),
        None => linux_v4l2_video_format(fourcc, width, height, stride),
    }
}
