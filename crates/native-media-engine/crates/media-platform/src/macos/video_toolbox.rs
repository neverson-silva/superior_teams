//! VideoToolbox encoding for retained Core Video frames.

use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicI32, AtomicU64, Ordering},
    },
};

use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
    CMVideoFormatDescriptionGetHEVCParameterSetAtIndex, kCMTimeInvalid, kCMVideoCodecType_H264,
    kCMVideoCodecType_HEVC,
};
use objc2_core_video::{
    CVPixelBuffer, kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_422YpCbCr8_yuvs,
};
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionCopyProperty, VTSessionSetProperty,
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_ProfileLevel, kVTCompressionPropertyKey_RealTime,
    kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
    kVTEncodeFrameOptionKey_ForceKeyFrame, kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel,
    kVTProfileLevel_H264_High_AutoLevel, kVTProfileLevel_H264_Main_AutoLevel,
    kVTProfileLevel_HEVC_Main_AutoLevel, kVTProfileLevel_HEVC_Main10_AutoLevel,
    kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder,
    kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
};
use superiorteams_media_core::{
    codec::{
        EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoPacketQueue,
        EncodedVideoPacketQueueError, EncodedVideoPacketQueueMetrics,
        EncodedVideoPacketQueuePushErrorKind, EncodedVideoStreamConfig,
        EncodedVideoStreamConfigError, HardwareAccelerationPolicy, NativeEncodedPacketPayload,
        NativeEncodedVideoParameterSets, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
    },
    frame::VideoFrame,
};

use super::core_video::MacCoreVideoPixelBuffer;
use super::video_output_pool::{MacCoreVideoOutputPool, MacCoreVideoOutputPoolError};

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
const NANOSECONDS_TIMESCALE: i32 = 1_000_000_000;

/// A bounded VideoToolbox encoder. The callback retains CoreMedia's encoded
/// sample and queues borrowed views of every block-buffer segment; it does not
/// flatten fragmented output into a Rust allocation. Camera surfaces remain
/// native until VideoToolbox consumes them. This does not promise that the
/// driver avoids internal transfers.
pub struct MacVideoEncoder {
    session: CFRetained<VTCompressionSession>,
    callbacks: Box<EncoderCallbacks>,
    queue: Arc<EncodedVideoPacketQueue>,
    frames_submitted: AtomicU64,
    config: VideoEncoderConfig,
    duration: CMTime,
    hardware_accelerated: Option<bool>,
    last_timestamp_ns: Option<u64>,
    force_next_keyframe: bool,
    finished: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacVideoEncoderMetrics {
    pub frames_submitted: u64,
    pub frames_encoded: u64,
    pub frames_dropped: u64,
    pub callback_errors: u64,
    /// Encoded payload bytes wrapped as retained native CoreMedia segments.
    /// This is a reference count metric, not proof about copies inside Apple
    /// frameworks, drivers, or hardware.
    pub native_packet_bytes_wrapped: u64,
    pub outputs_rejected_oversized: u64,
    pub last_callback_status: Option<i32>,
    pub queue: EncodedVideoPacketQueueMetrics,
}

struct EncoderCallbacks {
    queue: Arc<EncodedVideoPacketQueue>,
    codec: VideoCodec,
    width: u32,
    height: u32,
    stream_config: OnceLock<Arc<EncodedVideoStreamConfig>>,
    max_packet_bytes: usize,
    duration_ns: u64,
    frames_encoded: AtomicU64,
    frames_dropped: AtomicU64,
    callback_errors: AtomicU64,
    native_packet_bytes_wrapped: AtomicU64,
    outputs_rejected_oversized: AtomicU64,
    last_callback_status: AtomicI32,
}

impl MacVideoEncoder {
    pub fn new(
        config: VideoEncoderConfig,
        packet_queue_capacity: usize,
        max_packet_bytes: usize,
    ) -> Result<Self, MacVideoEncoderError> {
        let width =
            i32::try_from(config.width).map_err(|_| MacVideoEncoderError::DimensionOutOfRange)?;
        let height =
            i32::try_from(config.height).map_err(|_| MacVideoEncoderError::DimensionOutOfRange)?;
        let duration_ns = frame_duration_ns(config)?;
        let duration_value =
            i64::try_from(duration_ns).map_err(|_| MacVideoEncoderError::DurationOutOfRange)?;
        // SAFETY: Timescale is positive and duration was validated above.
        let duration = unsafe { CMTime::new(duration_value, NANOSECONDS_TIMESCALE) };
        let source_image_buffer_attributes =
            source_image_buffer_attributes(config.width, config.height, config.input_pixel_format)?;
        let queue = Arc::new(
            EncodedVideoPacketQueue::new(packet_queue_capacity, max_packet_bytes)
                .map_err(MacVideoEncoderError::PacketQueue)?,
        );
        let callbacks = Box::new(EncoderCallbacks {
            queue: Arc::clone(&queue),
            codec: config.codec,
            width: config.width,
            height: config.height,
            stream_config: OnceLock::new(),
            max_packet_bytes,
            duration_ns,
            frames_encoded: AtomicU64::new(0),
            frames_dropped: AtomicU64::new(0),
            callback_errors: AtomicU64::new(0),
            native_packet_bytes_wrapped: AtomicU64::new(0),
            outputs_rejected_oversized: AtomicU64::new(0),
            last_callback_status: AtomicI32::new(0),
        });

        let encoder_specification = encoder_specification(config.acceleration);
        let mut raw_session = ptr::null_mut();
        // SAFETY: Width/height and codec are validated. The callback refcon
        // points to a stable Box retained until all pending frames are flushed
        // in `finish`/`drop`. The callback only reads immutable fields and
        // atomic counters, and retains bounded CoreMedia samples in a
        // thread-safe queue. VideoToolbox invokes it in decode order, possibly
        // off-thread.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                width,
                height,
                codec_type(config.codec),
                Some(&encoder_specification),
                source_image_buffer_attributes.as_deref(),
                None,
                Some(compression_output_callback),
                (&*callbacks as *const EncoderCallbacks).cast_mut().cast(),
                NonNull::from(&mut raw_session),
            )
        };
        if status != 0 {
            return Err(MacVideoEncoderError::SessionCreate(status));
        }
        let raw_session =
            NonNull::new(raw_session).ok_or(MacVideoEncoderError::SessionCreateReturnedNull)?;
        // SAFETY: VTCompressionSessionCreate returned a +1 retained session.
        let session: CFRetained<VTCompressionSession> =
            unsafe { CFRetained::from_raw(raw_session) };
        let mut encoder = Self {
            session,
            callbacks,
            queue,
            frames_submitted: AtomicU64::new(0),
            config,
            duration,
            hardware_accelerated: None,
            last_timestamp_ns: None,
            force_next_keyframe: false,
            finished: false,
        };

        encoder.configure()?;
        // SAFETY: The session is live and valid. Preparing is a bounded native
        // allocation/setup step, not a camera or permission operation.
        let status = unsafe { encoder.session.prepare_to_encode_frames() };
        if status != 0 {
            return Err(MacVideoEncoderError::Prepare(status));
        }
        encoder.hardware_accelerated = query_hardware_acceleration(&encoder.session);
        if config.acceleration == HardwareAccelerationPolicy::RequireHardware
            && encoder.hardware_accelerated != Some(true)
        {
            return Err(MacVideoEncoderError::HardwareAccelerationNotConfirmed(
                encoder.hardware_accelerated,
            ));
        }
        Ok(encoder)
    }

    /// Submit one native AVFoundation camera frame. The frame is retained by
    /// VideoToolbox as needed; its CVPixelBuffer is never CPU-mapped here.
    pub fn encode(&mut self, frame: &VideoFrame) -> Result<(), MacVideoEncoderError> {
        if self.finished {
            return Err(MacVideoEncoderError::AlreadyFinished);
        }
        let metadata = frame.metadata();
        if metadata.format.width < self.config.width || metadata.format.height < self.config.height
        {
            return Err(MacVideoEncoderError::FrameDimensionsMismatch {
                expected: (self.config.width, self.config.height),
                actual: (metadata.format.width, metadata.format.height),
            });
        }
        if let Some(expected) = self.config.input_pixel_format {
            if metadata.format.pixel_format != expected {
                return Err(MacVideoEncoderError::InputPixelFormatMismatch {
                    expected,
                    actual: metadata.format.pixel_format,
                });
            }
        }
        if self
            .last_timestamp_ns
            .is_some_and(|last| metadata.timestamp_ns <= last)
        {
            return Err(MacVideoEncoderError::TimestampNotMonotonic);
        }
        let sequence = usize::try_from(metadata.sequence)
            .map_err(|_| MacVideoEncoderError::SequenceOutOfRange)?;
        let resource = Self::native_input(frame)?;
        let timestamp = i64::try_from(metadata.timestamp_ns)
            .map_err(|_| MacVideoEncoderError::TimestampOutOfRange)?;
        // Strict provenance is preserved: VideoToolbox treats this as an
        // opaque token and returns it unchanged; no code dereferences it.
        let source_frame_refcon = ptr::without_provenance_mut(sequence);
        let presentation_time = unsafe { CMTime::new(timestamp, NANOSECONDS_TIMESCALE) };
        let mut flags = VTEncodeInfoFlags::empty();
        let frame_properties = self.force_next_keyframe.then(force_keyframe_properties);
        let status = resource.with_pixel_buffer(|pixel_buffer: &CVPixelBuffer| {
            // SAFETY: The pixel buffer is retained by the frame, matches the
            // configured geometry, and remains immutable for this submission.
            unsafe {
                self.session.encode_frame(
                    pixel_buffer,
                    presentation_time,
                    self.duration,
                    frame_properties.as_deref(),
                    source_frame_refcon,
                    &mut flags,
                )
            }
        });
        if status != 0 {
            return Err(MacVideoEncoderError::Encode(status));
        }
        if !flags.contains(VTEncodeInfoFlags::FrameDropped) {
            self.force_next_keyframe = false;
        }
        self.last_timestamp_ns = Some(metadata.timestamp_ns);
        self.frames_submitted.fetch_add(1, Ordering::Relaxed);
        if flags.contains(VTEncodeInfoFlags::FrameDropped) {
            self.callbacks
                .frames_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn set_target_bitrate(&mut self, bitrate_bps: u32) -> Result<(), MacVideoEncoderError> {
        if self.finished {
            return Err(MacVideoEncoderError::AlreadyFinished);
        }
        let bitrate = CFNumber::new_i32(
            i32::try_from(bitrate_bps)
                .map_err(|_| MacVideoEncoderError::NumericPropertyOutOfRange("bitrate"))?,
        );
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_AverageBitRate },
            &bitrate,
            "average bitrate",
        )?;
        self.config.target_bitrate_bps = bitrate_bps;
        Ok(())
    }

    pub fn request_keyframe(&mut self) -> Result<(), MacVideoEncoderError> {
        if self.finished {
            return Err(MacVideoEncoderError::AlreadyFinished);
        }
        self.force_next_keyframe = true;
        Ok(())
    }

    pub(crate) fn native_input(
        frame: &VideoFrame,
    ) -> Result<&MacCoreVideoPixelBuffer, MacVideoEncoderError> {
        let resource = frame
            .native_resource()
            .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
            .ok_or(MacVideoEncoderError::UnsupportedFrameStorage)?;
        if !resource.is_iosurface_backed() {
            return Err(MacVideoEncoderError::InputPixelBufferNotIOSurfaceBacked);
        }
        Ok(resource)
    }

    pub fn try_next_packet(&self) -> Option<EncodedVideoPacket> {
        self.queue.try_pop()
    }

    /// Wrap the pool selected by VideoToolbox for this exact compression
    /// session. Metal can write directly into these session-compatible source
    /// surfaces before they are submitted to the encoder.
    pub fn core_video_output_pool(
        &self,
        maximum_buffers: usize,
    ) -> Result<MacCoreVideoOutputPool, MacVideoEncoderError> {
        let pixel_format = self
            .config
            .input_pixel_format
            .ok_or(MacVideoEncoderError::InputPixelFormatRequired)?;
        if pixel_format != superiorteams_media_core::frame::PixelFormat::Bgra8 {
            return Err(MacVideoEncoderError::OutputPoolRequiresBgra);
        }
        // SAFETY: The retained compression session is live and exposes its
        // configured source pixel-buffer pool after session preparation.
        let pool = unsafe { self.session.pixel_buffer_pool() }
            .ok_or(MacVideoEncoderError::EncoderOutputPoolUnavailable)?;
        MacCoreVideoOutputPool::from_video_toolbox_pool(
            pool,
            self.config.width,
            self.config.height,
            maximum_buffers,
        )
        .map_err(MacVideoEncoderError::EncoderOutputPool)
    }

    /// Returns the codec configuration once VideoToolbox has emitted its
    /// first sample. Consumers can pass this to a platform decoder alongside
    /// packets from this encoder.
    pub fn stream_config(&self) -> Option<Arc<EncodedVideoStreamConfig>> {
        self.callbacks.stream_config.get().cloned()
    }

    pub fn hardware_accelerated(&self) -> Option<bool> {
        query_hardware_acceleration(&self.session).or(self.hardware_accelerated)
    }

    pub fn metrics(&self) -> MacVideoEncoderMetrics {
        MacVideoEncoderMetrics {
            frames_submitted: self.frames_submitted.load(Ordering::Relaxed),
            frames_encoded: self.callbacks.frames_encoded.load(Ordering::Relaxed),
            frames_dropped: self.callbacks.frames_dropped.load(Ordering::Relaxed),
            callback_errors: self.callbacks.callback_errors.load(Ordering::Relaxed),
            native_packet_bytes_wrapped: self
                .callbacks
                .native_packet_bytes_wrapped
                .load(Ordering::Relaxed),
            outputs_rejected_oversized: self
                .callbacks
                .outputs_rejected_oversized
                .load(Ordering::Relaxed),
            last_callback_status: match self.callbacks.last_callback_status.load(Ordering::Relaxed)
            {
                0 => None,
                status => Some(status),
            },
            queue: self.queue.metrics(),
        }
    }

    /// Flush all submitted frames and invalidate the native session. Safe to
    /// call more than once.
    pub fn finish(&mut self) -> Result<(), MacVideoEncoderError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        // SAFETY: This asks VideoToolbox to synchronously emit all pending
        // output callbacks before the callback context is released.
        let flush_status = unsafe { self.session.complete_frames(kCMTimeInvalid) };
        // SAFETY: The retained session is live and may be invalidated once.
        unsafe { self.session.invalidate() };
        if flush_status != 0 {
            return Err(MacVideoEncoderError::Flush(flush_status));
        }
        Ok(())
    }

    fn configure(&mut self) -> Result<(), MacVideoEncoderError> {
        let profile = profile_string(self.config.profile);
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_ProfileLevel },
            profile,
            "profile level",
        )?;
        let bitrate = CFNumber::new_i32(
            i32::try_from(self.config.target_bitrate_bps)
                .map_err(|_| MacVideoEncoderError::NumericPropertyOutOfRange("bitrate"))?,
        );
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_AverageBitRate },
            &bitrate,
            "average bitrate",
        )?;
        let keyframe_interval =
            CFNumber::new_i32(i32::try_from(self.config.keyframe_interval).map_err(|_| {
                MacVideoEncoderError::NumericPropertyOutOfRange("keyframe interval")
            })?);
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_MaxKeyFrameInterval },
            &keyframe_interval,
            "keyframe interval",
        )?;
        let frame_rate = CFNumber::new_f64(
            f64::from(self.config.frame_rate_numerator)
                / f64::from(self.config.frame_rate_denominator),
        );
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_ExpectedFrameRate },
            &frame_rate,
            "expected frame rate",
        )?;
        let realtime = CFBoolean::new(true);
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_RealTime },
            realtime,
            "realtime mode",
        )?;
        let no_reordering = CFBoolean::new(false);
        set_property(
            &self.session,
            unsafe { kVTCompressionPropertyKey_AllowFrameReordering },
            no_reordering,
            "frame reordering",
        )?;
        Ok(())
    }
}

impl Drop for MacVideoEncoder {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

unsafe extern "C-unwind" fn compression_output_callback(
    output_callback_ref_con: *mut c_void,
    source_frame_refcon: *mut c_void,
    status: i32,
    info_flags: VTEncodeInfoFlags,
    sample_buffer: *mut CMSampleBuffer,
) {
    if output_callback_ref_con.is_null() {
        return;
    }
    // SAFETY: VTCompressionSessionCreate was given a pointer to a stable boxed
    // EncoderCallbacks and finish waits for completion before its Box drops.
    let callbacks = unsafe { &*output_callback_ref_con.cast::<EncoderCallbacks>() };
    if status != 0 {
        callbacks
            .last_callback_status
            .store(status, Ordering::Relaxed);
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if info_flags.contains(VTEncodeInfoFlags::FrameDropped) || sample_buffer.is_null() {
        callbacks.frames_dropped.fetch_add(1, Ordering::Relaxed);
        return;
    }

    // SAFETY: A non-null CMSampleBuffer is borrowed for the callback duration.
    let sample_buffer = unsafe { &*sample_buffer };
    if callbacks.stream_config.get().is_none() {
        let Some(format_description) = (unsafe { sample_buffer.format_description() }) else {
            callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if cache_stream_config(callbacks, &format_description).is_err() {
            callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    // SAFETY: These CoreMedia getters are read-only and the sample remains live.
    let Some(data_buffer) = (unsafe { sample_buffer.data_buffer() }) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    // SAFETY: The CoreMedia block buffer is valid for the callback duration,
    // and its reported length is checked against the configured cap.
    let byte_count = unsafe { data_buffer.data_length() };
    if byte_count == 0 {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if byte_count > callbacks.max_packet_bytes {
        callbacks
            .outputs_rejected_oversized
            .fetch_add(1, Ordering::Relaxed);
        return;
    }
    // SAFETY: The read-only sample buffer contains a valid presentation time.
    let presentation_time = unsafe { sample_buffer.presentation_time_stamp() };
    let Some(timestamp_ns) = cm_time_to_ns(presentation_time) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    // Most VideoToolbox access units are one contiguous CoreMedia region.
    // Keep that common case inline; allocate a Vec only if CoreMedia exposes
    // multiple blocks. The packet retains the sample that owns every region.
    let mut first_segment: Option<MacEncodedPacketSegment> = None;
    let mut additional_segments: Option<Vec<MacEncodedPacketSegment>> = None;
    let mut offset = 0_usize;
    while offset < byte_count {
        let mut contiguous_length = 0_usize;
        let mut total_length = 0_usize;
        let mut payload_pointer = ptr::null_mut();
        // SAFETY: All output slots are valid and the retained block buffer is
        // live. CoreMedia returns a borrowed contiguous view beginning at the
        // requested offset; retaining the sample keeps its block alive.
        let pointer_status = unsafe {
            data_buffer.data_pointer(
                offset,
                &mut contiguous_length,
                &mut total_length,
                &mut payload_pointer,
            )
        };
        if pointer_status != 0 {
            callbacks
                .last_callback_status
                .store(pointer_status, Ordering::Relaxed);
            callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let Some(payload_pointer) = NonNull::new(payload_pointer.cast::<u8>()) else {
            callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if total_length != byte_count
            || contiguous_length == 0
            || contiguous_length > byte_count - offset
        {
            callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let segment = MacEncodedPacketSegment {
            data_pointer: payload_pointer.as_ptr() as usize,
            data_length: contiguous_length,
        };
        if let Some(segments) = additional_segments.as_mut() {
            segments.push(segment);
        } else if first_segment.is_none() {
            first_segment = Some(segment);
        } else {
            let Some(first_segment) = first_segment.take() else {
                callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
                return;
            };
            additional_segments = Some(vec![first_segment, segment]);
        }
        offset += contiguous_length;
    }
    let segments = match additional_segments {
        Some(segments) => MacEncodedPacketSegments::Multiple(segments),
        None => match first_segment {
            Some(segment) => MacEncodedPacketSegments::Single(segment),
            None => {
                callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
                return;
            }
        },
    };
    let sequence = u64::try_from(source_frame_refcon.addr()).unwrap_or(u64::MAX);
    // SAFETY: VideoToolbox lends the sample only for this callback. Retaining
    // it keeps every borrowed segment alive while the packet is queued.
    let retained_sample = unsafe { CFRetained::retain(NonNull::from(sample_buffer)) };
    let payload = Arc::new(MacEncodedPacketPayload {
        _sample_buffer: retained_sample,
        segments,
        byte_length: byte_count,
    });
    let packet = EncodedVideoPacket::from_native(
        EncodedVideoPacketMetadata {
            sequence,
            timestamp_ns,
            duration_ns: callbacks.duration_ns,
            keyframe: None,
        },
        payload,
    );
    let Ok(packet) = packet else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    callbacks.native_packet_bytes_wrapped.fetch_add(
        u64::try_from(byte_count).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
    callbacks.frames_encoded.fetch_add(1, Ordering::Relaxed);
    match callbacks.queue.try_push(packet) {
        Ok(()) => {}
        Err(error) => {
            if matches!(error.kind, EncodedVideoPacketQueuePushErrorKind::Full) {
                // The queue tracks this loss directly.
            } else {
                callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

struct MacEncodedPacketPayload {
    // Retaining this object keeps all CoreMedia blocks backing these pointers
    // alive. The packet and segment layout are immutable after construction.
    _sample_buffer: CFRetained<CMSampleBuffer>,
    segments: MacEncodedPacketSegments,
    byte_length: usize,
}

enum MacEncodedPacketSegments {
    Single(MacEncodedPacketSegment),
    Multiple(Vec<MacEncodedPacketSegment>),
}

impl MacEncodedPacketSegments {
    fn len(&self) -> usize {
        match self {
            Self::Single(_) => 1,
            Self::Multiple(segments) => segments.len(),
        }
    }

    fn get(&self, index: usize) -> Option<&MacEncodedPacketSegment> {
        match self {
            Self::Single(segment) => (index == 0).then_some(segment),
            Self::Multiple(segments) => segments.get(index),
        }
    }
}

struct MacEncodedPacketSegment {
    data_pointer: usize,
    data_length: usize,
}

// SAFETY: The retained CMSampleBuffer is immutable after the encoder callback
// and CoreMedia permits retained sample buffers to move across worker queues.
unsafe impl Send for MacEncodedPacketPayload {}

// SAFETY: The payload pointer is read-only and remains valid for the lifetime
// of the retained sample buffer. No mutable access is exposed.
unsafe impl Sync for MacEncodedPacketPayload {}

impl NativeEncodedPacketPayload for MacEncodedPacketPayload {
    fn byte_len(&self) -> usize {
        self.byte_length
    }

    fn segment_count(&self) -> usize {
        self.segments.len()
    }

    fn segment(&self, index: usize) -> Option<&[u8]> {
        let segment = self.segments.get(index)?;
        // SAFETY: The retained sample buffer keeps the CoreMedia block that
        // backs this immutable contiguous region alive. Construction obtained
        // the pointer and length from `CMBlockBufferGetDataPointer`.
        Some(unsafe {
            std::slice::from_raw_parts(segment.data_pointer as *const u8, segment.data_length)
        })
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn source_image_buffer_attributes(
    width: u32,
    height: u32,
    pixel_format: Option<superiorteams_media_core::frame::PixelFormat>,
) -> Result<Option<CFRetained<CFDictionary>>, MacVideoEncoderError> {
    let Some(pixel_format) = pixel_format else {
        return Ok(None);
    };
    let core_video_format = match pixel_format {
        superiorteams_media_core::frame::PixelFormat::Bgra8 => kCVPixelFormatType_32BGRA,
        superiorteams_media_core::frame::PixelFormat::Nv12 => {
            kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        }
        superiorteams_media_core::frame::PixelFormat::P010 => {
            kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange
        }
        superiorteams_media_core::frame::PixelFormat::Yuyv => kCVPixelFormatType_422YpCbCr8_yuvs,
        unsupported => {
            return Err(MacVideoEncoderError::InputPixelFormatUnsupported(
                unsupported,
            ));
        }
    };
    let width = i32::try_from(width).map_err(|_| MacVideoEncoderError::DimensionOutOfRange)?;
    let height = i32::try_from(height).map_err(|_| MacVideoEncoderError::DimensionOutOfRange)?;
    let width = CFNumber::new_i32(width);
    let height = CFNumber::new_i32(height);
    let pixel_format = CFNumber::new_i32(core_video_format as i32);
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    let attributes = CFMutableDictionary::<CFString, CFType>::with_capacity(5);
    // SAFETY: The documented VideoToolbox source-image attributes receive
    // Core Video-compatible CF values; Metal uses the session pool surfaces.
    unsafe {
        attributes.set(kCVPixelBufferWidthKey, &width);
        attributes.set(kCVPixelBufferHeightKey, &height);
        attributes.set(kCVPixelBufferPixelFormatTypeKey, &pixel_format);
        attributes.set(kCVPixelBufferMetalCompatibilityKey, CFBoolean::new(true));
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &iosurface_properties);
        Ok(Some(CFRetained::cast_unchecked::<CFDictionary>(attributes)))
    }
}

fn cache_stream_config(
    callbacks: &EncoderCallbacks,
    format_description: &CMFormatDescription,
) -> Result<(), EncodedVideoStreamConfigError> {
    let (parameter_sets, nal_length_bytes) =
        retain_parameter_sets(format_description, callbacks.codec)?;
    let nal_length_bytes = u8::try_from(nal_length_bytes)
        .map_err(|_| EncodedVideoStreamConfigError::InvalidNalLengthField)?;
    let stream_config = EncodedVideoStreamConfig::from_native(
        callbacks.codec,
        callbacks.width,
        callbacks.height,
        nal_length_bytes,
        parameter_sets,
    )?;
    // A concurrent first callback may already have published the config.
    let _ = callbacks.stream_config.set(Arc::new(stream_config));
    Ok(())
}

pub(super) struct MacNativeCodecParameterSets {
    format_description: CFRetained<CMFormatDescription>,
    codec: VideoCodec,
    count: usize,
}

impl NativeEncodedVideoParameterSets for MacNativeCodecParameterSets {
    fn parameter_set_count(&self) -> usize {
        self.count
    }

    fn parameter_set(&self, index: usize) -> Option<&[u8]> {
        native_parameter_set(&self.format_description, self.codec, index)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl MacNativeCodecParameterSets {
    pub(super) fn retained_format_description(&self) -> &CFRetained<CMFormatDescription> {
        &self.format_description
    }
}

fn retain_parameter_sets(
    format_description: &CMFormatDescription,
    codec: VideoCodec,
) -> Result<(Arc<dyn NativeEncodedVideoParameterSets>, i32), EncodedVideoStreamConfigError> {
    let mut parameter_set_count = 0;
    let mut nal_length_bytes = 0;
    let is_h264 = codec == VideoCodec::H264;
    // SAFETY: `format_description` is retained throughout this function and
    // the query only writes the count and length field width.
    let status = unsafe {
        if is_h264 {
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format_description,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut parameter_set_count,
                &mut nal_length_bytes,
            )
        } else {
            CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                format_description,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut parameter_set_count,
                &mut nal_length_bytes,
            )
        }
    };
    if status != 0 || parameter_set_count == 0 || parameter_set_count > 32 {
        return Err(EncodedVideoStreamConfigError::MissingParameterSets);
    }

    // SAFETY: The callback's format description is a live Core Foundation
    // object. Retaining it keeps CoreMedia's parameter-set pointers valid for
    // every clone of the stream config.
    let format_description = unsafe { CFRetained::retain(NonNull::from(format_description)) };
    let parameter_sets = Arc::new(MacNativeCodecParameterSets {
        format_description,
        codec,
        count: parameter_set_count,
    });
    for index in 0..parameter_set_count {
        if parameter_sets.parameter_set(index).is_none() {
            return Err(EncodedVideoStreamConfigError::MissingParameterSets);
        }
    }
    Ok((parameter_sets, nal_length_bytes))
}

fn native_parameter_set(
    format_description: &CMFormatDescription,
    codec: VideoCodec,
    index: usize,
) -> Option<&[u8]> {
    let mut parameter_set = ptr::null();
    let mut parameter_set_size = 0;
    // SAFETY: The caller retains format_description while this borrowed view
    // is used. CoreMedia returns an immutable pointer into that description.
    let status = unsafe {
        match codec {
            VideoCodec::H264 => CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format_description,
                index,
                &mut parameter_set,
                &mut parameter_set_size,
                ptr::null_mut(),
                ptr::null_mut(),
            ),
            VideoCodec::Hevc => CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                format_description,
                index,
                &mut parameter_set,
                &mut parameter_set_size,
                ptr::null_mut(),
                ptr::null_mut(),
            ),
        }
    };
    if status != 0 || parameter_set.is_null() || parameter_set_size == 0 {
        return None;
    }
    // SAFETY: The retained CoreMedia format description owns this immutable
    // range, and the returned slice cannot outlive its borrow.
    Some(unsafe { std::slice::from_raw_parts(parameter_set, parameter_set_size) })
}

fn encoder_specification(policy: HardwareAccelerationPolicy) -> CFRetained<CFDictionary> {
    let (key, value) = match policy {
        HardwareAccelerationPolicy::PreferHardware => unsafe {
            (
                kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder,
                CFBoolean::new(true),
            )
        },
        HardwareAccelerationPolicy::RequireHardware => unsafe {
            (
                kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
                CFBoolean::new(true),
            )
        },
        HardwareAccelerationPolicy::SoftwareOnly => unsafe {
            (
                kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder,
                CFBoolean::new(false),
            )
        },
    };
    let keys: [&CFString; 1] = [key];
    let values: [&CFType; 1] = [value];
    let dictionary = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    // SAFETY: CFDictionary's key/value generic parameters are phantom API
    // guards only. The native dictionary owns valid CFString keys and CFType
    // values, so erasing those type parameters for the VideoToolbox ABI is safe.
    unsafe { CFRetained::cast_unchecked(dictionary) }
}

fn force_keyframe_properties() -> CFRetained<CFDictionary> {
    let key = unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame };
    let value = CFBoolean::new(true);
    let keys: [&CFString; 1] = [key];
    let values: [&CFType; 1] = [value];
    let dictionary = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    // SAFETY: The dictionary contains the framework key and a retained CFBoolean.
    unsafe { CFRetained::cast_unchecked(dictionary) }
}

fn profile_string(profile: VideoCodecProfile) -> &'static CFString {
    // SAFETY: These are immutable VideoToolbox framework constants.
    unsafe {
        match profile {
            VideoCodecProfile::H264Baseline => kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel,
            VideoCodecProfile::H264Main => kVTProfileLevel_H264_Main_AutoLevel,
            VideoCodecProfile::H264High => kVTProfileLevel_H264_High_AutoLevel,
            VideoCodecProfile::HevcMain => kVTProfileLevel_HEVC_Main_AutoLevel,
            VideoCodecProfile::HevcMain10 => kVTProfileLevel_HEVC_Main10_AutoLevel,
        }
    }
}

fn codec_type(codec: VideoCodec) -> u32 {
    match codec {
        VideoCodec::H264 => kCMVideoCodecType_H264,
        VideoCodec::Hevc => kCMVideoCodecType_HEVC,
    }
}

fn frame_duration_ns(config: VideoEncoderConfig) -> Result<u64, MacVideoEncoderError> {
    let numerator = u128::from(config.frame_rate_denominator)
        .saturating_mul(u128::from(NANOSECONDS_PER_SECOND));
    let duration = numerator / u128::from(config.frame_rate_numerator);
    if duration == 0 {
        return Err(MacVideoEncoderError::DurationOutOfRange);
    }
    u64::try_from(duration).map_err(|_| MacVideoEncoderError::DurationOutOfRange)
}

fn set_property(
    session: &CFRetained<VTCompressionSession>,
    key: &CFString,
    value: &CFType,
    name: &'static str,
) -> Result<(), MacVideoEncoderError> {
    // SAFETY: `session` is a live compression session; VideoToolbox property
    // keys and CF values are from the framework or valid retained objects.
    let status = unsafe { VTSessionSetProperty(session, key, Some(value)) };
    if status == 0 {
        Ok(())
    } else {
        Err(MacVideoEncoderError::SetProperty { name, status })
    }
}

fn query_hardware_acceleration(session: &CFRetained<VTCompressionSession>) -> Option<bool> {
    let key = unsafe { kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder };
    let mut raw_value: *mut CFType = ptr::null_mut();
    // SAFETY: The live session and output pointer satisfy VTSessionCopyProperty;
    // VideoToolbox returns a retained CF object on success.
    let status = unsafe {
        VTSessionCopyProperty(
            session,
            key,
            None,
            (&mut raw_value as *mut *mut CFType).cast(),
        )
    };
    if status != 0 {
        return None;
    }
    let raw_value = NonNull::new(raw_value)?;
    // SAFETY: VTSessionCopyProperty returns a +1 retained CF object on success.
    let value = unsafe { CFRetained::from_raw(raw_value) };
    value
        .downcast::<CFBoolean>()
        .ok()
        .map(|value| value.as_bool())
}

fn cm_time_to_ns(time: CMTime) -> Option<u64> {
    if time.timescale <= 0 || time.value < 0 {
        return None;
    }
    u64::try_from(
        i128::from(time.value)
            .checked_mul(i128::from(NANOSECONDS_PER_SECOND))?
            .checked_div(i128::from(time.timescale))?,
    )
    .ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacVideoEncoderError {
    PacketQueue(EncodedVideoPacketQueueError),
    DimensionOutOfRange,
    DurationOutOfRange,
    NumericPropertyOutOfRange(&'static str),
    SessionCreate(i32),
    SessionCreateReturnedNull,
    SetProperty {
        name: &'static str,
        status: i32,
    },
    Prepare(i32),
    HardwareAccelerationNotConfirmed(Option<bool>),
    UnsupportedFrameStorage,
    InputPixelBufferNotIOSurfaceBacked,
    InputPixelFormatRequired,
    InputPixelFormatUnsupported(superiorteams_media_core::frame::PixelFormat),
    InputPixelFormatMismatch {
        expected: superiorteams_media_core::frame::PixelFormat,
        actual: superiorteams_media_core::frame::PixelFormat,
    },
    OutputPoolRequiresBgra,
    EncoderOutputPoolUnavailable,
    EncoderOutputPool(MacCoreVideoOutputPoolError),
    FrameDimensionsMismatch {
        expected: (u32, u32),
        actual: (u32, u32),
    },
    TimestampNotMonotonic,
    TimestampOutOfRange,
    SequenceOutOfRange,
    Encode(i32),
    Flush(i32),
    AlreadyFinished,
}

impl std::fmt::Display for MacVideoEncoderError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "macOS VideoToolbox encoder error: {self:?}")
    }
}

impl std::error::Error for MacVideoEncoderError {}

impl From<EncodedVideoPacketQueueError> for MacVideoEncoderError {
    fn from(error: EncodedVideoPacketQueueError) -> Self {
        Self::PacketQueue(error)
    }
}
