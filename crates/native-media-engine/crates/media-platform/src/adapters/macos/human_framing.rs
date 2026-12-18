use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2_core_foundation::CGRect;
use objc2_foundation::NSArray;
use objc2_vision::{
    VNDetectHumanRectanglesRequest, VNHumanObservation, VNRequest, VNSequenceRequestHandler,
};
use superiorteams_media_core::frame::VideoFrame;

use crate::macos::MacCoreVideoPixelBuffer;

/// Tracks the largest visible upper-body rectangle and smooths its crop target.
pub(super) struct MacHumanFramer {
    request: Retained<VNDetectHumanRectanglesRequest>,
    handler: Retained<VNSequenceRequestHandler>,
    last_inference: Option<Instant>,
    last_crop: Option<[f32; 4]>,
}

impl MacHumanFramer {
    pub(super) fn new() -> Result<Self, String> {
        // SAFETY: Vision owns and validates the request/handler objects.
        let request = unsafe { VNDetectHumanRectanglesRequest::new() };
        unsafe { request.setUpperBodyOnly(true) };
        // SAFETY: This handler is confined to the video worker.
        let handler = unsafe { VNSequenceRequestHandler::new() };
        Ok(Self {
            request,
            handler,
            last_inference: None,
            last_crop: None,
        })
    }

    /// Return a smoothed normalized top-left crop, keeping the source aspect
    /// ratio and enough margin for head/shoulder movement.
    pub(super) fn crop_for_frame(
        &mut self,
        frame: &VideoFrame,
    ) -> Result<Option<[f32; 4]>, String> {
        if self
            .last_inference
            .is_some_and(|last| last.elapsed() < Duration::from_millis(100))
        {
            return Ok(self.last_crop);
        }
        let source = frame
            .native_resource()
            .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
            .ok_or_else(|| {
                "Vision human framing requires a native Core Video camera frame".to_owned()
            })?;
        let aspect =
            frame.metadata().format.width as f32 / frame.metadata().format.height.max(1) as f32;
        let detected = source.with_pixel_buffer(|pixel_buffer| {
            let request_ref: &VNRequest = &self.request;
            let requests = NSArray::from_slice(&[request_ref]);
            // SAFETY: The request and pixel buffer remain alive through the
            // synchronous Vision call, and this handler is used serially.
            unsafe {
                self.handler
                    .performRequests_onCVPixelBuffer_error(&requests, pixel_buffer)
                    .map_err(|error| error.localizedDescription().to_string())?;
            }
            // SAFETY: Results are read after the synchronous request completes.
            let observations: Retained<NSArray<VNHumanObservation>> =
                unsafe { self.request.results().unwrap_or_else(NSArray::new) };
            let mut selected: Option<(f32, CGRect)> = None;
            for index in 0..observations.count() {
                let observation = observations.objectAtIndex(index);
                // SAFETY: The observation is owned by Vision's result array.
                let confidence: f32 = unsafe { objc2::msg_send![&*observation, confidence] };
                let bounds: CGRect = unsafe { objc2::msg_send![&*observation, boundingBox] };
                if selected.is_none_or(|(best, _)| confidence > best) {
                    selected = Some((confidence, bounds));
                }
            }
            Ok::<_, String>(selected.map(|(_, bounds)| crop_around(bounds, aspect)))
        })?;
        self.last_inference = Some(Instant::now());
        self.last_crop = match detected {
            Some(crop) => Some(match self.last_crop {
                Some(previous) => blend_crop(previous, crop, 0.25),
                None => crop,
            }),
            None => None,
        };
        Ok(self.last_crop)
    }
}

fn crop_around(bounds: CGRect, aspect: f32) -> [f32; 4] {
    let x = bounds.origin.x as f32;
    // Vision rectangles use a bottom-left origin; Metal texture sampling uses
    // top-left row order.
    let y = 1.0_f32 - (bounds.origin.y as f32 + bounds.size.height as f32);
    let subject_width = bounds.size.width as f32;
    let subject_height = bounds.size.height as f32;
    let mut width = (subject_width * 2.4).max(subject_height * 1.8 * aspect);
    width = width.clamp(0.5, 1.0);
    let mut height = width / aspect.max(0.1);
    if height > 1.0 {
        height = 1.0;
        width = height * aspect;
    }
    let center_x = x + subject_width * 0.5;
    // Keep extra room above the upper-body rectangle for head movement.
    let center_y = y + subject_height * 0.42;
    let left = (center_x - width * 0.5).clamp(0.0, 1.0 - width);
    let top = (center_y - height * 0.5).clamp(0.0, 1.0 - height);
    [left, top, width, height]
}

fn blend_crop(previous: [f32; 4], next: [f32; 4], factor: f32) -> [f32; 4] {
    let mut crop =
        std::array::from_fn(|index| previous[index] * (1.0 - factor) + next[index] * factor);
    crop[2] = crop[2].clamp(0.5, 1.0);
    crop[3] = crop[3].clamp(0.25, 1.0);
    crop[0] = crop[0].clamp(0.0, 1.0 - crop[2]);
    crop[1] = crop[1].clamp(0.0, 1.0 - crop[3]);
    crop
}
