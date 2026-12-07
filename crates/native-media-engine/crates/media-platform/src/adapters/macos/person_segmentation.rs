use std::{
    ptr::NonNull,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use objc2::rc::{Retained, autoreleasepool};
use objc2_core_foundation::CFRetained;
use objc2_core_video::{CVPixelBuffer, kCVPixelFormatType_OneComponent8};
use objc2_foundation::NSArray;
use objc2_vision::{
    VNGeneratePersonSegmentationRequest, VNGeneratePersonSegmentationRequestQualityLevel,
    VNPixelBufferObservation, VNRequest, VNSequenceRequestHandler,
};
use superiorteams_media_core::frame::VideoFrame;

use crate::{MacCoreVideoPixelBuffer, wrap_core_video_pixel_buffer};

const INFERENCE_INTERVAL: Duration = Duration::from_millis(66);
const MAX_MASK_AGE: Duration = Duration::from_millis(500);
const MAX_INFERENCE_AGE: Duration = Duration::from_secs(1);
// Vision can spend several seconds loading/compiling its person segmentation
// model the first time it is used in a process. Do not classify that cold
// start as a broken effect using the steady-state mask timeout.
const INITIAL_MASK_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs temporal Vision segmentation on a dedicated worker. Capture/encode
/// only submit frames and consume the latest completed mask; they never wait
/// for model inference.
pub(super) struct MacPersonSegmenter {
    frames: Option<SyncSender<VideoFrame>>,
    results: Receiver<Result<VideoFrame, String>>,
    worker: Option<JoinHandle<()>>,
    last_mask: Option<VideoFrame>,
    last_mask_at: Option<Instant>,
    first_requested_at: Option<Instant>,
    last_requested_at: Option<Instant>,
    first_error_at: Option<Instant>,
    last_error: Option<String>,
}

impl MacPersonSegmenter {
    pub(super) fn new() -> Result<Self, String> {
        let (frame_sender, frame_receiver) = mpsc::sync_channel::<VideoFrame>(1);
        let (result_sender, results) = mpsc::sync_channel::<Result<VideoFrame, String>>(1);
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("superiorteams-vision-person-mask".into())
            .spawn(move || {
                let state = autoreleasepool(|_| MacPersonSegmenterState::new());
                let mut segmenter = match state {
                    Ok(segmenter) => {
                        let _ = ready_sender.send(Ok(()));
                        segmenter
                    }
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };
                while let Ok(frame) = frame_receiver.recv() {
                    let result = autoreleasepool(|_| segmenter.mask_for_frame(&frame));
                    match result_sender.try_send(result) {
                        Ok(()) | Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Disconnected(_)) => break,
                    }
                }
            })
            .map_err(|error| format!("could not start Vision segmentation worker: {error}"))?;

        match ready_receiver.recv() {
            Ok(Ok(())) => Ok(Self {
                frames: Some(frame_sender),
                results,
                worker: Some(worker),
                last_mask: None,
                last_mask_at: None,
                first_requested_at: None,
                last_requested_at: None,
                first_error_at: None,
                last_error: None,
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(_) => {
                let _ = worker.join();
                Err("Vision segmentation worker stopped during initialization".into())
            }
        }
    }

    /// Enqueue at most one inference every ~66 ms and return the newest mask
    /// available. `Ok(None)` means the first/next inference is still running;
    /// callers can continue video without blocking until a mask is ready.
    pub(super) fn mask_for_frame(
        &mut self,
        frame: &VideoFrame,
    ) -> Result<Option<VideoFrame>, String> {
        loop {
            match self.results.try_recv() {
                Ok(Ok(mask)) => {
                    self.last_mask = Some(mask);
                    self.last_mask_at = Some(Instant::now());
                    self.first_requested_at = None;
                    self.first_error_at = None;
                    self.last_error = None;
                }
                Ok(Err(error)) => {
                    self.first_error_at.get_or_insert_with(Instant::now);
                    self.last_error = Some(error);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.first_error_at.get_or_insert_with(Instant::now);
                    self.last_error
                        .get_or_insert_with(|| "Vision segmentation worker stopped".into());
                    break;
                }
            }
        }

        let now = Instant::now();
        if self
            .last_requested_at
            .is_none_or(|last| now.duration_since(last) >= INFERENCE_INTERVAL)
        {
            let Some(frames) = self.frames.as_ref() else {
                return Err("Vision segmentation worker is closed".into());
            };
            match frames.try_send(frame.clone()) {
                Ok(()) => {
                    self.first_requested_at.get_or_insert(now);
                    self.last_requested_at = Some(now);
                }
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => {
                    self.frames = None;
                    self.first_error_at.get_or_insert(now);
                    self.last_error
                        .get_or_insert_with(|| "Vision segmentation worker stopped".into());
                }
            }
        }

        if let (Some(mask), Some(mask_at)) = (&self.last_mask, self.last_mask_at)
            && mask_at.elapsed() < MAX_MASK_AGE
        {
            return Ok(Some(mask.clone()));
        }

        if self
            .last_requested_at
            .is_some_and(|last| last.elapsed() >= MAX_INFERENCE_AGE)
        {
            self.first_error_at.get_or_insert(now);
            self.last_error.get_or_insert_with(|| {
                "Vision person segmentation did not return a mask within one second".into()
            });
        }
        let failure_is_persistent = if self.last_mask.is_none() {
            self.first_requested_at
                .is_some_and(|first| first.elapsed() >= INITIAL_MASK_TIMEOUT)
        } else {
            self.first_error_at
                .is_some_and(|first| first.elapsed() >= MAX_MASK_AGE)
        };
        if self.first_error_at.is_some() && failure_is_persistent {
            return Err(self
                .last_error
                .clone()
                .unwrap_or_else(|| "Vision did not produce a person mask".into()));
        }
        Ok(None)
    }
}

impl Drop for MacPersonSegmenter {
    fn drop(&mut self) {
        // VNSequenceRequestHandler cannot cancel an in-flight synchronous
        // Vision request. Close the bounded input so the worker exits as soon
        // as that request returns, but never block camera/preview shutdown on
        // Vision model execution. Dropping JoinHandle detaches the worker;
        // its retained state is released when it observes the closed channel.
        drop(self.frames.take());
        drop(self.worker.take());
    }
}

/// Vision request and sequence handler live only on the dedicated worker.
struct MacPersonSegmenterState {
    request: Retained<VNGeneratePersonSegmentationRequest>,
    handler: Retained<VNSequenceRequestHandler>,
}

impl MacPersonSegmenterState {
    fn new() -> Result<Self, String> {
        // SAFETY: Vision owns and validates the request/handler objects.
        let request = unsafe { VNGeneratePersonSegmentationRequest::new() };
        unsafe {
            // Accurate adds Vision's matting refinement to the high-accuracy
            // segmentation output. Fast deliberately returns a lower-quality
            // mask, which produces blocky holes around hair, hands and edges.
            request.setQualityLevel(VNGeneratePersonSegmentationRequestQualityLevel::Accurate);
            request.setOutputPixelFormat(kCVPixelFormatType_OneComponent8);
        }
        // SAFETY: This handler is confined to the dedicated segmentation worker.
        let handler = unsafe { VNSequenceRequestHandler::new() };
        Ok(Self { request, handler })
    }

    fn mask_for_frame(&mut self, frame: &VideoFrame) -> Result<VideoFrame, String> {
        let source = frame
            .native_resource()
            .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
            .ok_or_else(|| {
                "Vision person segmentation requires a native Core Video camera frame".to_owned()
            })?;

        source.with_pixel_buffer(|pixel_buffer| {
            let request_ref: &VNRequest = &self.request;
            let requests = NSArray::from_slice(&[request_ref]);
            // SAFETY: The request list and camera pixel buffer remain alive for
            // the synchronous Vision call. The same handler is used serially.
            unsafe {
                self.handler
                    .performRequests_onCVPixelBuffer_error(&requests, pixel_buffer)
                    .map_err(|error| error.localizedDescription().to_string())?;
            }
            // SAFETY: Results are read only after performRequests has completed.
            let result: Retained<VNPixelBufferObservation> = unsafe {
                self.request
                    .results()
                    .and_then(|results| (results.count() > 0).then(|| results.objectAtIndex(0)))
                    .ok_or_else(|| "Vision did not produce a person mask".to_owned())?
            };
            // SAFETY: The observation owns the returned Core Video buffer. CFRetained
            // takes an additional CF retain, and the Objective-C retain is dropped
            // after the wrapper has acquired its own lease.
            let mask: Retained<CVPixelBuffer> = unsafe { result.pixelBuffer() };
            let mask_cf = unsafe { CFRetained::retain(NonNull::from(mask.as_ref())) };
            wrap_core_video_pixel_buffer(
                mask_cf,
                "vision-person-mask",
                "macos-vision",
                frame.metadata().sequence,
                frame.metadata().timestamp_ns,
            )
            .map_err(|error| format!("could not wrap Vision person mask: {error:?}"))
        })
    }
}
