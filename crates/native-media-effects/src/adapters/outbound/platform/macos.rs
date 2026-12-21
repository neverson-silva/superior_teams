//! macOS platform capability detection and native Apple Vision segmentation adapter.

use crate::domain::compute::HardwareBackend;

pub fn collect_backends(
    detected: &mut Vec<HardwareBackend>,
    eligible: &mut Vec<HardwareBackend>,
) -> bool {
    if cfg!(target_os = "macos") {
        detected.push(HardwareBackend::Metal);
        if cfg!(target_arch = "aarch64") {
            // Apple Silicon includes Apple Neural Engine; Core ML / Vision can
            // schedule on ANE, though exclusive NPU execution is not guaranteed.
            detected.push(HardwareBackend::AppleNeuralEngine);
        }
        detected.push(HardwareBackend::AppleVision);

        eligible.push(HardwareBackend::Metal);
        eligible.push(HardwareBackend::AppleVision);
    }
    false
}

#[cfg(target_os = "macos")]
mod vision_impl {
    use std::ptr::{self, NonNull};

    use objc2::rc::{Retained, autoreleasepool};
    use objc2_core_foundation::CFRetained;
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress,
        CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        kCVPixelFormatType_32BGRA, kCVPixelFormatType_OneComponent8, kCVReturnSuccess,
    };
    use objc2_foundation::NSArray;
    use objc2_vision::{
        VNGeneratePersonSegmentationRequest, VNGeneratePersonSegmentationRequestQualityLevel,
        VNPixelBufferObservation, VNRequest, VNSequenceRequestHandler,
    };
    use superiorteams_media_core::frame::{PixelFormat, VideoFrame};

    use crate::application::ports::outbound::{PersonSegmentationPort, SegmentationMask};
    use crate::domain::compute::{HardwareBackend, QualityProfile};
    use crate::domain::errors::EffectsError;

    /// Real macOS Apple Vision person segmenter backed by
    /// `VNGeneratePersonSegmentationRequest`.
    ///
    /// Note: Apple Vision manages hardware scheduling internally across ANE,
    /// GPU, and CPU; this adapter reports [`HardwareBackend::AppleVision`]
    /// rather than falsely claiming exclusive NPU execution.
    pub struct AppleVisionSegmenter {
        request: Retained<VNGeneratePersonSegmentationRequest>,
        handler: Retained<VNSequenceRequestHandler>,
        cached_input_pb: Option<(usize, usize, CFRetained<CVPixelBuffer>)>,
        inferences_completed: u64,
    }

    // SAFETY: `VNGeneratePersonSegmentationRequest`, `VNSequenceRequestHandler`,
    // and the cached `CVPixelBuffer` are used serially on the single owning
    // pipeline thread (`&mut self`).
    unsafe impl Send for AppleVisionSegmenter {}

    impl AppleVisionSegmenter {
        pub fn new() -> Result<Self, EffectsError> {
            autoreleasepool(|_| {
                // SAFETY: Vision owns and validates the request and sequence handler.
                let request = unsafe { VNGeneratePersonSegmentationRequest::new() };
                unsafe {
                    // Balanced delivers ~12 ms real-time person segmentation on
                    // Apple Silicon (paired with our GPU Joint Bilateral RGB-guided
                    // edge refiner for crisp hair and shoulder boundaries).
                    request
                        .setQualityLevel(VNGeneratePersonSegmentationRequestQualityLevel::Balanced);
                    request.setOutputPixelFormat(kCVPixelFormatType_OneComponent8);
                }
                let handler = unsafe { VNSequenceRequestHandler::new() };
                Ok(Self {
                    request,
                    handler,
                    cached_input_pb: None,
                    inferences_completed: 0,
                })
            })
        }

        pub fn inferences_completed(&self) -> u64 {
            self.inferences_completed
        }
    }

    impl PersonSegmentationPort for AppleVisionSegmenter {
        fn backend(&self) -> HardwareBackend {
            HardwareBackend::AppleVision
        }

        fn set_quality(&mut self, quality: QualityProfile) {
            let level = match quality {
                QualityProfile::Low | QualityProfile::Medium => {
                    VNGeneratePersonSegmentationRequestQualityLevel::Fast
                }
                QualityProfile::High | QualityProfile::Auto => {
                    VNGeneratePersonSegmentationRequestQualityLevel::Balanced
                }
                QualityProfile::Ultra => VNGeneratePersonSegmentationRequestQualityLevel::Accurate,
            };
            autoreleasepool(|_| unsafe {
                if self.request.qualityLevel() != level {
                    self.request.setQualityLevel(level);
                }
            });
        }

        fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
            let meta = frame.metadata();
            let fmt = &meta.format;
            let w = fmt.width as usize;
            let h = fmt.height as usize;
            let Some(src_bytes) = frame.cpu_bytes() else {
                return Err(EffectsError::UnsupportedFormat(
                    "AppleVisionSegmenter CPU path requires CPU-accessible frame bytes".to_owned(),
                ));
            };
            if !matches!(fmt.pixel_format, PixelFormat::Rgba8 | PixelFormat::Bgra8) {
                return Err(EffectsError::UnsupportedFormat(format!(
                    "AppleVisionSegmenter expects Rgba8 or Bgra8, got {:?}",
                    fmt.pixel_format
                )));
            }

            autoreleasepool(|_| {
                let needs_new_pb = self
                    .cached_input_pb
                    .as_ref()
                    .is_none_or(|(pw, ph, _)| *pw != w || *ph != h);
                if needs_new_pb {
                    let mut raw_pb: *mut CVPixelBuffer = ptr::null_mut();
                    // SAFETY: `raw_pb` is a valid out-pointer; `kCVPixelFormatType_32BGRA`
                    // allocates a standard BGRA8 pixel buffer of dimensions `w x h`.
                    let status = unsafe {
                        CVPixelBufferCreate(
                            None,
                            w,
                            h,
                            kCVPixelFormatType_32BGRA,
                            None,
                            NonNull::from(&mut raw_pb),
                        )
                    };
                    if status != kCVReturnSuccess || raw_pb.is_null() {
                        return Err(EffectsError::ResourceExhausted(format!(
                            "CVPixelBufferCreate failed with status {status}"
                        )));
                    }
                    // SAFETY: `CVPixelBufferCreate` returns a +1 owned CF object.
                    let pb = unsafe { CFRetained::from_raw(NonNull::new_unchecked(raw_pb)) };
                    self.cached_input_pb = Some((w, h, pb));
                }
                let pixel_buffer = &self
                    .cached_input_pb
                    .as_ref()
                    .expect("cached pixel buffer initialized")
                    .2;

                // Upload frame bytes into the reused CVPixelBuffer (converting RGBA -> BGRA if needed).
                let lock_res = unsafe {
                    CVPixelBufferLockBaseAddress(pixel_buffer, CVPixelBufferLockFlags(0))
                };
                if lock_res != kCVReturnSuccess {
                    return Err(EffectsError::ResourceExhausted(format!(
                        "CVPixelBufferLockBaseAddress failed with status {lock_res}"
                    )));
                }
                let base = CVPixelBufferGetBaseAddress(pixel_buffer) as *mut u8;
                let dst_stride = CVPixelBufferGetBytesPerRow(pixel_buffer);
                if !base.is_null() && dst_stride >= w * 4 {
                    let plane = &fmt.planes[0];
                    let src_off = plane.offset.unwrap_or(0);
                    for y in 0..h {
                        let src_row = &src_bytes[src_off + y * plane.row_stride
                            ..src_off + y * plane.row_stride + w * 4];
                        // SAFETY: Locked buffer is valid for `h * dst_stride` bytes.
                        let dst_row = unsafe {
                            std::slice::from_raw_parts_mut(base.add(y * dst_stride), w * 4)
                        };
                        if fmt.pixel_format == PixelFormat::Bgra8 {
                            dst_row.copy_from_slice(src_row);
                        } else {
                            for (s, d) in src_row
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
                            {
                                d[0] = s[2];
                                d[1] = s[1];
                                d[2] = s[0];
                                d[3] = s[3];
                            }
                        }
                    }
                }
                unsafe {
                    CVPixelBufferUnlockBaseAddress(pixel_buffer, CVPixelBufferLockFlags(0));
                }

                // Execute Vision person segmentation request.
                let request_ref: &VNRequest = &self.request;
                let requests = NSArray::from_slice(&[request_ref]);
                // SAFETY: `requests` and `pixel_buffer` remain alive for the synchronous call.
                unsafe {
                    self.handler
                        .performRequests_onCVPixelBuffer_error(&requests, pixel_buffer)
                        .map_err(|err| {
                            EffectsError::InferenceFailed(err.localizedDescription().to_string())
                        })?;
                }

                // Read the resulting OneComponent8 segmentation mask.
                // SAFETY: `results()` is read after `performRequests` succeeded.
                let obs: Retained<VNPixelBufferObservation> = unsafe {
                    self.request
                        .results()
                        .and_then(|r| (r.count() > 0).then(|| r.objectAtIndex(0)))
                        .ok_or_else(|| {
                            EffectsError::InferenceFailed(
                                "Apple Vision did not return a person mask observation".to_owned(),
                            )
                        })?
                };
                // SAFETY: `obs.pixelBuffer()` returns a valid CVPixelBuffer owned by the observation.
                let mask_pb = unsafe { obs.pixelBuffer() };
                let mw = CVPixelBufferGetWidth(&mask_pb);
                let mh = CVPixelBufferGetHeight(&mask_pb);
                let lock_mask = unsafe {
                    CVPixelBufferLockBaseAddress(&mask_pb, CVPixelBufferLockFlags::ReadOnly)
                };
                if lock_mask != kCVReturnSuccess {
                    return Err(EffectsError::InferenceFailed(format!(
                        "failed to lock Vision mask buffer: {lock_mask}"
                    )));
                }
                let mask_base = CVPixelBufferGetBaseAddress(&mask_pb) as *const u8;
                let mask_stride = CVPixelBufferGetBytesPerRow(&mask_pb);
                let mut mask_data = vec![0u8; mw * mh];
                if !mask_base.is_null() && mask_stride >= mw {
                    for y in 0..mh {
                        // SAFETY: Locked read-only buffer has at least `mh * mask_stride` bytes.
                        let row = unsafe {
                            std::slice::from_raw_parts(mask_base.add(y * mask_stride), mw)
                        };
                        mask_data[y * mw..(y + 1) * mw].copy_from_slice(row);
                    }
                }
                unsafe {
                    CVPixelBufferUnlockBaseAddress(&mask_pb, CVPixelBufferLockFlags::ReadOnly);
                }

                self.inferences_completed += 1;
                Ok(SegmentationMask {
                    is_alpha_matte: false,
                    width: mw as u32,
                    height: mh as u32,
                    timestamp_ns: meta.timestamp_ns,
                    data: mask_data,
                    probabilities: None,
                })
            })
        }

        fn reset(&mut self) {
            self.cached_input_pb = None;
        }
    }
}

#[cfg(target_os = "macos")]
pub use vision_impl::AppleVisionSegmenter;
