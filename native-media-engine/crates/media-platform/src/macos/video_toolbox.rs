//! VideoToolbox encoding for retained Core Video frames.

use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, AtomicU64, Ordering},
    },
};

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
    CMVideoFormatDescriptionGetHEVCParameterSetAtIndex, kCMTimeInvalid, kCMVideoCodecType_H264,
    kCMVideoCodecType_HEVC,
};
use objc2_core_video::CVPixelBuffer;
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionCopyProperty, VTSessionSetProperty,
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_ProfileLevel, kVTCompressionPropertyKey_RealTime,
    kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
    kVTProfileLevel_H264_Baseline_AutoLevel, kVTProfileLevel_H264_High_AutoLevel,
    kVTProfileLevel_H264_Main_AutoLevel, kVTProfileLevel_HEVC_Main_AutoLevel,
    kVTProfileLevel_HEVC_Main10_AutoLevel,
    kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder,
    kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
};
use superiorteams_media_core::{
    codec::{
        EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoPacketQueue,
        EncodedVideoPacketQueueError, EncodedVideoPacketQueueMetrics,
        EncodedVideoPacketQueuePushErrorKind, EncodedVideoStreamConfig,
        EncodedVideoStreamConfigError, HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile,
        VideoEncoderConfig,
    },
    frame::VideoFrame,
};

use super::core_video::MacCoreVideoPixelBuffer;

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
const NANOSECONDS_TIMESCALE: i32 = 1_000_000_000;

/// A bounded VideoToolbox encoder. Encoded packets are copied out of CoreMedia
/// into a size-limited Rust queue; camera surfaces remain native until VT reads
/// them. This does not promise that the driver avoids an internal copy.
pub struct MacVideoEncoder {
    session: CFRetained<VTCompressionSession>,
    callbacks: Box<EncoderCallbacks>,
    queue: Arc<EncodedVideoPacketQueue>,
    frames_submitted: AtomicU64,
    config: VideoEncoderConfig,
    duration_ns: u64,
    hardware_accelerated: Option<bool>,
    last_timestamp_ns: Option<u64>,
    finished: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacVideoEncoderMetrics {
    pub frames_submitted: u64,
    pub frames_encoded: u64,
    pub frames_dropped: u64,
    pub callback_errors: u64,
    pub bytes_copied_from_core_media: u64,
    pub outputs_rejected_oversized: u64,
    pub last_callback_status: Option<i32>,
    pub queue: EncodedVideoPacketQueueMetrics,
}

struct EncoderCallbacks {
    queue: Arc<EncodedVideoPacketQueue>,
    codec: VideoCodec,
    width: u32,
    height: u32,
    stream_config: Mutex<Option<Arc<EncodedVideoStreamConfig>>>,
    duration_ns: u64,
    frames_encoded: AtomicU64,
    frames_dropped: AtomicU64,
    callback_errors: AtomicU64,
    bytes_copied_from_core_media: AtomicU64,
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
        let queue = Arc::new(
            EncodedVideoPacketQueue::new(packet_queue_capacity, max_packet_bytes)
                .map_err(MacVideoEncoderError::PacketQueue)?,
        );
        let callbacks = Box::new(EncoderCallbacks {
            queue: Arc::clone(&queue),
            codec: config.codec,
            width: config.width,
            height: config.height,
            stream_config: Mutex::new(None),
            duration_ns,
            frames_encoded: AtomicU64::new(0),
            frames_dropped: AtomicU64::new(0),
            callback_errors: AtomicU64::new(0),
            bytes_copied_from_core_media: AtomicU64::new(0),
            outputs_rejected_oversized: AtomicU64::new(0),
            last_callback_status: AtomicI32::new(0),
        });

        let encoder_specification = encoder_specification(config.acceleration);
        let mut raw_session = ptr::null_mut();
        // SAFETY: Width/height and codec are validated. The callback refcon
        // points to a stable Box retained until all pending frames are flushed
        // in `finish`/`drop`. The callback only reads immutable fields and
        // atomic counters, and copies bounded bitstream output to a thread-safe
        // queue. VideoToolbox invokes it in decode order, possibly off-thread.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                width,
                height,
                codec_type(config.codec),
                Some(&encoder_specification),
                None,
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
            duration_ns,
            hardware_accelerated: None,
            last_timestamp_ns: None,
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
        if metadata.format.width != self.config.width
            || metadata.format.height != self.config.height
        {
            return Err(MacVideoEncoderError::FrameDimensionsMismatch {
                expected: (self.config.width, self.config.height),
                actual: (metadata.format.width, metadata.format.height),
            });
        }
        if self
            .last_timestamp_ns
            .is_some_and(|last| metadata.timestamp_ns <= last)
        {
            return Err(MacVideoEncoderError::TimestampNotMonotonic);
        }
        let sequence = usize::try_from(metadata.sequence)
            .map_err(|_| MacVideoEncoderError::SequenceOutOfRange)?;
        let Some(resource) = frame
            .native_resource()
            .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        else {
            return Err(MacVideoEncoderError::UnsupportedFrameStorage);
        };
        let timestamp = i64::try_from(metadata.timestamp_ns)
            .map_err(|_| MacVideoEncoderError::TimestampOutOfRange)?;
        // Strict provenance is preserved: VideoToolbox treats this as an
        // opaque token and returns it unchanged; no code dereferences it.
        let source_frame_refcon = ptr::without_provenance_mut(sequence);
        let presentation_time = unsafe { CMTime::new(timestamp, NANOSECONDS_TIMESCALE) };
        let duration = unsafe {
            CMTime::new(
                i64::try_from(self.duration_ns)
                    .map_err(|_| MacVideoEncoderError::DurationOutOfRange)?,
                NANOSECONDS_TIMESCALE,
            )
        };
        let mut flags = VTEncodeInfoFlags::empty();
        let status = resource.with_pixel_buffer(|pixel_buffer: &CVPixelBuffer| {
            // SAFETY: The pixel buffer is retained by the frame, matches the
            // configured geometry, and remains immutable for this submission.
            unsafe {
                self.session.encode_frame(
                    pixel_buffer,
                    presentation_time,
                    duration,
                    None,
                    source_frame_refcon,
                    &mut flags,
                )
            }
        });
        if status != 0 {
            return Err(MacVideoEncoderError::Encode(status));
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

    pub fn try_next_packet(&self) -> Option<EncodedVideoPacket> {
        self.queue.try_pop()
    }

    /// Returns the codec configuration once VideoToolbox has emitted its
    /// first sample. Consumers can pass this to a platform decoder alongside
    /// packets from this encoder.
    pub fn stream_config(&self) -> Option<Arc<EncodedVideoStreamConfig>> {
        self.callbacks
            .stream_config
            .lock()
            .ok()
            .and_then(|config| config.clone())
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
            bytes_copied_from_core_media: self
                .callbacks
                .bytes_copied_from_core_media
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
    let Some(format_description) = (unsafe { sample_buffer.format_description() }) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    if cache_stream_config(callbacks, &format_description).is_err() {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // SAFETY: These CoreMedia getters are read-only and the sample remains live.
    let Some(data_buffer) = (unsafe { sample_buffer.data_buffer() }) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    // SAFETY: The retained CoreMedia block buffer is valid for the duration of
    // the copy and its reported length is checked against the configured cap.
    let byte_count = unsafe { data_buffer.data_length() };
    let max_bytes = callbacks.queue.metrics().max_packet_bytes;
    if byte_count == 0 {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if byte_count > max_bytes {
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
    let mut payload = vec![0; byte_count];
    let Some(destination) = NonNull::new(payload.as_mut_ptr().cast::<c_void>()) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    // SAFETY: payload owns `byte_count` writable bytes and the block buffer
    // length was checked to be nonzero and no greater than the configured cap.
    let copy_status = unsafe { data_buffer.copy_data_bytes(0, byte_count, destination) };
    if copy_status != 0 {
        callbacks
            .last_callback_status
            .store(copy_status, Ordering::Relaxed);
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    }
    callbacks
        .bytes_copied_from_core_media
        .fetch_add(byte_count as u64, Ordering::Relaxed);
    let sequence = u64::try_from(source_frame_refcon.addr()).unwrap_or(u64::MAX);
    let packet = EncodedVideoPacket::new(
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

fn cache_stream_config(
    callbacks: &EncoderCallbacks,
    format_description: &CMFormatDescription,
) -> Result<(), EncodedVideoStreamConfigError> {
    let mut slot = callbacks
        .stream_config
        .lock()
        .map_err(|_| EncodedVideoStreamConfigError::MissingParameterSets)?;
    if slot.is_some() {
        return Ok(());
    }

    let (parameter_sets, nal_length_bytes) = match callbacks.codec {
        VideoCodec::H264 => copy_parameter_sets(format_description, true)?,
        VideoCodec::Hevc => copy_parameter_sets(format_description, false)?,
    };
    let nal_length_bytes = u8::try_from(nal_length_bytes)
        .map_err(|_| EncodedVideoStreamConfigError::InvalidNalLengthField)?;
    let stream_config = EncodedVideoStreamConfig::new(
        callbacks.codec,
        callbacks.width,
        callbacks.height,
        nal_length_bytes,
        parameter_sets,
    )?;
    *slot = Some(Arc::new(stream_config));
    Ok(())
}

fn copy_parameter_sets(
    format_description: &CMFormatDescription,
    is_h264: bool,
) -> Result<(Vec<Vec<u8>>, i32), EncodedVideoStreamConfigError> {
    let mut parameter_set_count = 0;
    let mut nal_length_bytes = 0;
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

    let mut sets = Vec::with_capacity(parameter_set_count);
    for index in 0..parameter_set_count {
        let mut parameter_set = ptr::null();
        let mut parameter_set_size = 0;
        // SAFETY: The retained format description owns the returned internal
        // pointer until the bytes are copied below.
        let status = unsafe {
            if is_h264 {
                CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    format_description,
                    index,
                    &mut parameter_set,
                    &mut parameter_set_size,
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            } else {
                CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                    format_description,
                    index,
                    &mut parameter_set,
                    &mut parameter_set_size,
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            }
        };
        if status != 0 || parameter_set.is_null() || parameter_set_size == 0 {
            return Err(EncodedVideoStreamConfigError::MissingParameterSets);
        }
        if parameter_set_size > 1024 * 1024 {
            return Err(EncodedVideoStreamConfigError::ParameterSetTooLarge);
        }
        // SAFETY: CoreMedia guarantees this range remains valid while the
        // retained format description is alive; ownership is copied at once.
        let bytes = unsafe { std::slice::from_raw_parts(parameter_set, parameter_set_size) };
        sets.push(bytes.to_vec());
    }
    Ok((sets, nal_length_bytes))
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

fn profile_string(profile: VideoCodecProfile) -> &'static CFString {
    // SAFETY: These are immutable VideoToolbox framework constants.
    unsafe {
        match profile {
            VideoCodecProfile::H264Baseline => kVTProfileLevel_H264_Baseline_AutoLevel,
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
