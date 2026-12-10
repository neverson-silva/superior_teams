//! Bounded H.264 Annex-B decode for received meeting video.
//!
//! This is the software fallback decoder. The media pipeline can replace it
//! with a platform hardware decoder without changing the `I420Frame` output
//! contract.

use openh264::{OpenH264API, decoder::Decoder, formats::YUVSource};

const MAX_ACCESS_UNIT_BYTES: usize = 8 * 1024 * 1024;
const MAX_WIDTH: usize = 3840;
const MAX_HEIGHT: usize = 2160;
const MAX_PIXELS: usize = MAX_WIDTH * MAX_HEIGHT;

#[derive(Debug, Clone)]
pub struct I420Frame {
    pub width: u32,
    pub height: u32,
    /// Contiguous Y, U, V planes with no row padding.
    pub planes: Vec<u8>,
    pub timestamp_ms: u64,
}

#[derive(Debug)]
pub enum DecodeError {
    TooLarge,
    InvalidDimensions,
    Decoder(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => formatter
                .write_str("H.264 access unit or decoded frame exceeds the configured limit"),
            Self::InvalidDimensions => {
                formatter.write_str("H.264 frame dimensions are outside the supported range")
            }
            Self::Decoder(message) => write!(formatter, "H.264 decoder: {message}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Stateful decoder; keep one instance per incoming video SSRC.
pub struct H264Decoder {
    decoder: Decoder,
}

impl H264Decoder {
    pub fn new() -> Result<Self, DecodeError> {
        let api = OpenH264API::from_source();
        let decoder = Decoder::with_api_config(api, Default::default())
            .map_err(|error| DecodeError::Decoder(error.to_string()))?;
        Ok(Self { decoder })
    }

    /// Feed one complete Annex-B access unit. H.264 may buffer frames, so
    /// `Ok(None)` is normal until a picture is available.
    pub fn decode(&mut self, annex_b: &[u8]) -> Result<Option<I420Frame>, DecodeError> {
        if annex_b.is_empty() || annex_b.len() > MAX_ACCESS_UNIT_BYTES {
            return Err(DecodeError::TooLarge);
        }

        let Some(decoded) = self
            .decoder
            .decode(annex_b)
            .map_err(|error| DecodeError::Decoder(error.to_string()))?
        else {
            return Ok(None);
        };

        let (width, height) = decoded.dimensions();
        if width == 0
            || height == 0
            || width > MAX_WIDTH
            || height > MAX_HEIGHT
            || width
                .checked_mul(height)
                .is_none_or(|pixels| pixels > MAX_PIXELS)
            || width % 2 != 0
            || height % 2 != 0
        {
            return Err(DecodeError::InvalidDimensions);
        }

        let y_len = width
            .checked_mul(height)
            .ok_or(DecodeError::InvalidDimensions)?;
        let chroma_len = (width / 2)
            .checked_mul(height / 2)
            .ok_or(DecodeError::InvalidDimensions)?;
        let output_len = y_len
            .checked_add(chroma_len.checked_mul(2).ok_or(DecodeError::TooLarge)?)
            .ok_or(DecodeError::TooLarge)?;
        if output_len > MAX_PIXELS * 3 / 2 {
            return Err(DecodeError::TooLarge);
        }

        let mut planes = Vec::with_capacity(output_len);
        copy_plane(decoded.y(), width, height, decoded.strides().0, &mut planes);
        copy_plane(
            decoded.u(),
            width / 2,
            height / 2,
            decoded.strides().1,
            &mut planes,
        );
        copy_plane(
            decoded.v(),
            width / 2,
            height / 2,
            decoded.strides().2,
            &mut planes,
        );

        Ok(Some(I420Frame {
            width: width as u32,
            height: height as u32,
            planes,
            timestamp_ms: decoded
                .timestamp()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX),
        }))
    }
}

fn copy_plane(source: &[u8], width: usize, height: usize, stride: usize, output: &mut Vec<u8>) {
    for row in 0..height {
        let start = row * stride;
        output.extend_from_slice(&source[start..start + width]);
    }
}
