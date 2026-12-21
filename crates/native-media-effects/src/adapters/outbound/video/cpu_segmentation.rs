//! Deterministic CPU fallback person segmenter for emergency fallback and
//! geometric unit tests when neural segmentation is unavailable.

use superiorteams_media_core::frame::VideoFrame;

use crate::application::ports::outbound::{PersonSegmentationPort, SegmentationMask};
use crate::domain::compute::HardwareBackend;
use crate::domain::errors::EffectsError;

/// Deterministic, portable CPU person segmenter used only as an emergency
/// fallback (if neural segmentation fails) or in synthetic geometry tests.
pub struct CpuHeuristicSegmenter;

impl PersonSegmentationPort for CpuHeuristicSegmenter {
    fn backend(&self) -> HardwareBackend {
        if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) {
            HardwareBackend::CpuSimd
        } else {
            HardwareBackend::CpuScalar
        }
    }

    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        let meta = frame.metadata();
        let w = meta.format.width;
        let h = meta.format.height;
        if w == 0 || h == 0 {
            return Err(EffectsError::InvalidConfiguration(
                "cannot segment zero-sized frame".to_owned(),
            ));
        }

        let mut data = vec![0u8; (w as usize) * (h as usize)];
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.55;
        let rx = (w as f32 * 0.30).max(1.0);
        let ry = (h as f32 * 0.45).max(1.0);

        for y in 0..h as usize {
            let dy = (y as f32 - cy) / ry;
            for x in 0..w as usize {
                let dx = (x as f32 - cx) / rx;
                let dist = (dx * dx + dy * dy).sqrt();
                let val = if dist <= 0.75 {
                    255
                } else if dist <= 1.05 {
                    let t = (1.05 - dist) / 0.30;
                    (t * 255.0).round().clamp(0.0, 255.0) as u8
                } else {
                    0
                };
                data[y * w as usize + x] = val;
            }
        }

        Ok(SegmentationMask {
            is_alpha_matte: false,
            width: w,
            height: h,
            timestamp_ns: meta.timestamp_ns,
            data,
            probabilities: None,
        })
    }

    fn reset(&mut self) {}
}
