//! VideoToolbox decoding for bounded, length-prefixed AVC/HEVC packets.

use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
    kCFAllocatorNull,
};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime,
    CMVideoFormatDescriptionCreateFromH264ParameterSets,
    CMVideoFormatDescriptionCreateFromHEVCParameterSets, kCMTimeInvalid,
};
use objc2_core_video::{
    CVImageBuffer, CVPixelBuffer, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTSessionCopyProperty, kVTDecompressionPropertyKey_RealTime,
    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
    kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder,
    kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder,
};
use superiorteams_media_core::{
    codec::{EncodedVideoPacket, EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoCodec},
    frame::VideoFrame,
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};

use super::core_video::frame_from_pixel_buffer;

const NANOSECONDS_TIMESCALE: i32 = 1_000_000_000;
const MAX_ENCODED_PACKET_BYTES: usize = 16 * 1024 * 1024;

/// Core Video pixel format requested for decoded output. These native
/// surfaces can be imported into Metal without CPU conversion or readback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacVideoDecoderOutputPixelFormat {
    Nv12VideoRange,
    Nv12FullRange,
    P010VideoRange,
    P010FullRange,
    Bgra,
}

impl MacVideoDecoderOutputPixelFormat {
    const fn core_video_type(self) -> u32 {
        match self {
            Self::Nv12VideoRange => kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            Self::Nv12FullRange => kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            Self::P010VideoRange => kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
            Self::P010FullRange => kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
            Self::Bgra => kCVPixelFormatType_32BGRA,
        }
    }
}

/// A bounded VideoToolbox decoder. It wraps each borrowed packet payload in a
/// CoreMedia block reference without copying bytes and keeps decoded frames in
/// native CoreVideo buffers.
pub struct MacVideoDecoder {
    session: CFRetained<VTDecompressionSession>,
    callbacks: Box<DecoderCallbacks>,
    frames: Arc<VideoFrameQueue>,
    stream_config: Arc<EncodedVideoStreamConfig>,
    format_description: CFRetained<CMFormatDescription>,
    packets_submitted: u64,
    hardware_accelerated: Option<bool>,
    last_sequence: Option<u64>,
    last_timestamp_ns: Option<u64>,
    finished: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacVideoDecoderMetrics {
    pub packets_submitted: u64,
    pub frames_decoded: u64,
    pub frames_dropped: u64,
    pub callback_errors: u64,
    /// Input packet bytes represented by borrowed segments in a CoreMedia
    /// block buffer. This counts adapter references, not framework-internal
    /// copies that cannot be observed here.
    pub input_packet_bytes_wrapped: u64,
    pub last_callback_status: Option<i32>,
    pub frames: VideoFrameQueueMetrics,
}

struct DecoderCallbacks {
    frames: Arc<VideoFrameQueue>,
    frames_decoded: AtomicU64,
    frames_dropped: AtomicU64,
    callback_errors: AtomicU64,
    input_packet_bytes_wrapped: AtomicU64,
    last_callback_status: AtomicU64,
}

impl MacVideoDecoder {
    pub fn new(
        stream_config: Arc<EncodedVideoStreamConfig>,
        acceleration: HardwareAccelerationPolicy,
        frame_queue_capacity: usize,
    ) -> Result<Self, MacVideoDecoderError> {
        Self::new_with_output_pixel_format(stream_config, acceleration, frame_queue_capacity, None)
    }

    /// Create a decoder that asks VideoToolbox for one documented Core Video
    /// output format, such as P010 for a Main10 stream.
    pub fn new_with_output_pixel_format(
        stream_config: Arc<EncodedVideoStreamConfig>,
        acceleration: HardwareAccelerationPolicy,
        frame_queue_capacity: usize,
        output_pixel_format: Option<MacVideoDecoderOutputPixelFormat>,
    ) -> Result<Self, MacVideoDecoderError> {
        let format_description = create_video_format_description(&stream_config)?;
        let frames = Arc::new(VideoFrameQueue::new(frame_queue_capacity)?);
        let callbacks = Box::new(DecoderCallbacks {
            frames: Arc::clone(&frames),
            frames_decoded: AtomicU64::new(0),
            frames_dropped: AtomicU64::new(0),
            callback_errors: AtomicU64::new(0),
            input_packet_bytes_wrapped: AtomicU64::new(0),
            last_callback_status: AtomicU64::new(0),
        });
        let callback_record = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(decompression_output_callback),
            decompressionOutputRefCon: (&*callbacks as *const DecoderCallbacks).cast_mut().cast(),
        };
        let decoder_specification = decoder_specification(acceleration);
        let destination_image_buffer_attributes =
            output_pixel_format.map(destination_image_buffer_attributes);
        let mut raw_session = ptr::null_mut();
        // SAFETY: The format description, specification and callback record
        // remain valid for the create call. VideoToolbox copies the callback
        // record; its refcon targets a stable Box retained through invalidation.
        let status = unsafe {
            VTDecompressionSession::create(
                None,
                &format_description,
                Some(&decoder_specification),
                destination_image_buffer_attributes.as_deref(),
                &callback_record,
                NonNull::from(&mut raw_session),
            )
        };
        if status != 0 {
            return Err(MacVideoDecoderError::SessionCreate(status));
        }
        let raw_session =
            NonNull::new(raw_session).ok_or(MacVideoDecoderError::SessionCreateReturnedNull)?;
        // SAFETY: VTDecompressionSessionCreate returned a +1 retained session.
        let session: CFRetained<VTDecompressionSession> =
            unsafe { CFRetained::from_raw(raw_session) };
        let mut decoder = Self {
            session,
            callbacks,
            frames,
            stream_config,
            format_description,
            packets_submitted: 0,
            hardware_accelerated: None,
            last_sequence: None,
            last_timestamp_ns: None,
            finished: false,
        };
        decoder.set_realtime(true)?;
        decoder.hardware_accelerated = match acceleration {
            // Requiring hardware is part of VTDecompressionSessionCreate's
            // decoder specification; successful creation confirms the request
            // even on systems where the optional query property is unavailable.
            HardwareAccelerationPolicy::RequireHardware => Some(true),
            HardwareAccelerationPolicy::PreferHardware
            | HardwareAccelerationPolicy::SoftwareOnly => {
                query_hardware_acceleration(&decoder.session)
            }
        };
        Ok(decoder)
    }

    pub fn decode(&mut self, packet: &EncodedVideoPacket) -> Result<(), MacVideoDecoderError> {
        if self.finished {
            return Err(MacVideoDecoderError::AlreadyFinished);
        }
        if self
            .last_sequence
            .is_some_and(|last| packet.metadata.sequence <= last)
        {
            return Err(MacVideoDecoderError::SequenceNotMonotonic);
        }
        if self
            .last_timestamp_ns
            .is_some_and(|last| packet.metadata.timestamp_ns <= last)
        {
            return Err(MacVideoDecoderError::TimestampNotMonotonic);
        }
        if packet.payload_len() == 0 || packet.payload_len() > MAX_ENCODED_PACKET_BYTES {
            return Err(MacVideoDecoderError::PacketSizeOutOfRange {
                actual: packet.payload_len(),
                maximum: MAX_ENCODED_PACKET_BYTES,
            });
        }
        let sample_buffer = create_sample_buffer(&self.format_description, packet)?;
        let callback_errors_before = self.callbacks.callback_errors.load(Ordering::Relaxed);
        let mut info_flags = VTDecodeInfoFlags::empty();
        // Preserve the integer sequence value as an opaque token. The callback
        // reads only its address bits and never dereferences it.
        let frame_refcon = ptr::without_provenance_mut(
            usize::try_from(packet.metadata.sequence)
                .map_err(|_| MacVideoDecoderError::SequenceOutOfRange)?,
        );
        // SAFETY: The sample buffer and session are live. Both async flags are
        // clear, so VideoToolbox completes the callback before returning.
        let status = unsafe {
            self.session.decode_frame(
                &sample_buffer,
                VTDecodeFrameFlags::empty(),
                frame_refcon,
                &mut info_flags,
            )
        };
        if status != 0 {
            self.callbacks
                .last_callback_status
                .store(status as u64, Ordering::Relaxed);
            return Err(MacVideoDecoderError::Decode(status));
        }
        // decode_frame is synchronous: a successful submission can still have
        // failed in its output callback. Do not hide that failure from recovery.
        if self.callbacks.callback_errors.load(Ordering::Relaxed) != callback_errors_before {
            return Err(MacVideoDecoderError::OutputCallback(
                self.callbacks.last_callback_status.load(Ordering::Relaxed) as i32,
            ));
        }
        self.callbacks.input_packet_bytes_wrapped.fetch_add(
            u64::try_from(packet.payload_len()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        self.last_sequence = Some(packet.metadata.sequence);
        self.last_timestamp_ns = Some(packet.metadata.timestamp_ns);
        self.packets_submitted = self.packets_submitted.saturating_add(1);
        if info_flags.contains(VTDecodeInfoFlags::FrameDropped) {
            self.callbacks
                .frames_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn try_next_frame(&self) -> Option<VideoFrame> {
        self.frames.try_pop()
    }

    pub fn hardware_accelerated(&self) -> Option<bool> {
        query_hardware_acceleration(&self.session).or(self.hardware_accelerated)
    }

    pub fn stream_config(&self) -> &EncodedVideoStreamConfig {
        &self.stream_config
    }

    pub fn metrics(&self) -> MacVideoDecoderMetrics {
        MacVideoDecoderMetrics {
            packets_submitted: self.packets_submitted,
            frames_decoded: self.callbacks.frames_decoded.load(Ordering::Relaxed),
            frames_dropped: self.callbacks.frames_dropped.load(Ordering::Relaxed),
            callback_errors: self.callbacks.callback_errors.load(Ordering::Relaxed),
            input_packet_bytes_wrapped: self
                .callbacks
                .input_packet_bytes_wrapped
                .load(Ordering::Relaxed),
            last_callback_status: match self.callbacks.last_callback_status.load(Ordering::Relaxed)
            {
                0 => None,
                status => Some(status as i32),
            },
            frames: self.frames.metrics(),
        }
    }

    pub fn finish(&mut self) {
        if !self.finished {
            self.finished = true;
            // SAFETY: The session is valid and should be invalidated once.
            unsafe { self.session.invalidate() };
        }
    }

    fn set_realtime(&mut self, enabled: bool) -> Result<(), MacVideoDecoderError> {
        let value = CFBoolean::new(enabled);
        let key = unsafe { kVTDecompressionPropertyKey_RealTime };
        // SAFETY: This is a live decoder session and a valid boolean property.
        let status =
            unsafe { objc2_video_toolbox::VTSessionSetProperty(&self.session, key, Some(value)) };
        if status == 0 {
            Ok(())
        } else {
            Err(MacVideoDecoderError::SetRealtime(status))
        }
    }
}

impl Drop for MacVideoDecoder {
    fn drop(&mut self) {
        self.finish();
    }
}

fn create_video_format_description(
    config: &EncodedVideoStreamConfig,
) -> Result<CFRetained<CMFormatDescription>, MacVideoDecoderError> {
    if let Some(native) = config.native_parameter_sets_owner().and_then(|owner| {
        owner
            .as_any()
            .downcast_ref::<super::video_toolbox::MacNativeCodecParameterSets>()
    }) {
        return Ok(native.retained_format_description().clone());
    }

    let parameter_set_count = config.parameter_set_count();
    let mut pointers = Vec::with_capacity(parameter_set_count);
    let mut sizes = Vec::with_capacity(parameter_set_count);
    for index in 0..parameter_set_count {
        let parameter_set = config
            .parameter_set(index)
            .expect("validated parameter sets remain available");
        pointers.push(
            NonNull::new(parameter_set.as_ptr().cast_mut()).expect("parameter sets are non-empty"),
        );
        sizes.push(parameter_set.len());
    }
    let mut raw_description = ptr::null();
    let nal_length_bytes = i32::from(config.nal_unit_length_bytes());
    // SAFETY: The pointer and size arrays point into stable, non-empty slices
    // for the duration of this call; CoreMedia copies the parameter sets.
    let status = unsafe {
        match config.codec() {
            VideoCodec::H264 => CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                pointers.len(),
                NonNull::new(pointers.as_ptr().cast_mut()).expect("parameter sets are non-empty"),
                NonNull::new(sizes.as_ptr().cast_mut()).expect("parameter sets are non-empty"),
                nal_length_bytes,
                NonNull::from(&mut raw_description),
            ),
            VideoCodec::Hevc => CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                None,
                pointers.len(),
                NonNull::new(pointers.as_ptr().cast_mut()).expect("parameter sets are non-empty"),
                NonNull::new(sizes.as_ptr().cast_mut()).expect("parameter sets are non-empty"),
                nal_length_bytes,
                None,
                NonNull::from(&mut raw_description),
            ),
        }
    };
    if status != 0 {
        return Err(MacVideoDecoderError::FormatDescription(status));
    }
    let raw_description = NonNull::new(raw_description.cast_mut())
        .ok_or(MacVideoDecoderError::FormatDescriptionReturnedNull)?;
    // SAFETY: CoreMedia returned a +1 retained format description.
    Ok(unsafe { CFRetained::from_raw(raw_description) })
}

fn create_sample_buffer(
    format_description: &CMFormatDescription,
    packet: &EncodedVideoPacket,
) -> Result<CFRetained<CMSampleBuffer>, MacVideoDecoderError> {
    let segment_count = packet.segment_count();
    let segment_capacity = u32::try_from(segment_count)
        .map_err(|_| MacVideoDecoderError::BlockBufferSegmentCountOutOfRange)?;
    let mut raw_block = ptr::null_mut();
    // SAFETY: CoreMedia returns a +1 empty block buffer with room for the
    // packet's borrowed memory segments. The packet remains borrowed until the
    // synchronous decoder callback completes.
    let status = unsafe {
        CMBlockBuffer::create_empty(None, segment_capacity, 0, NonNull::from(&mut raw_block))
    };
    if status != 0 {
        return Err(MacVideoDecoderError::BlockBufferCreate(status));
    }
    let raw_block =
        NonNull::new(raw_block).ok_or(MacVideoDecoderError::BlockBufferCreateReturnedNull)?;
    // SAFETY: CMBlockBufferCreateEmpty returned a +1 retained block.
    let block = unsafe { CFRetained::<CMBlockBuffer>::from_raw(raw_block) };
    let no_deallocation = unsafe { kCFAllocatorNull }
        .expect("Core Foundation provides the no-deallocation allocator");
    for segment in packet.segments() {
        let source = NonNull::new(segment.as_ptr().cast_mut().cast::<c_void>())
            .ok_or(MacVideoDecoderError::BlockBufferAppend(-1))?;
        // SAFETY: Each segment is nonempty, immutable, and remains borrowed
        // from `packet` until synchronous decode finishes. kCFAllocatorNull
        // prevents CoreMedia from freeing the packet-owned memory.
        let status = unsafe {
            block.append_memory_block(
                source.as_ptr(),
                segment.len(),
                Some(no_deallocation),
                ptr::null(),
                0,
                segment.len(),
                0,
            )
        };
        if status != 0 {
            return Err(MacVideoDecoderError::BlockBufferAppend(status));
        }
    }

    let timestamp = ns_to_cm_time(packet.metadata.timestamp_ns)?;
    let duration = ns_to_cm_time(packet.metadata.duration_ns)?;
    let decode_time_stamp = unsafe { kCMTimeInvalid };
    let timing = CMSampleTimingInfo {
        duration,
        presentationTimeStamp: timestamp,
        decodeTimeStamp: decode_time_stamp,
    };
    let sample_size = packet.payload_len();
    let mut raw_sample = ptr::null_mut();
    // SAFETY: The block, format description, timing and size values remain
    // valid throughout the call; the returned sample retains its dependencies.
    let status = unsafe {
        CMSampleBuffer::create_ready(
            None,
            Some(&block),
            Some(format_description),
            1,
            1,
            &timing,
            1,
            &sample_size,
            NonNull::from(&mut raw_sample),
        )
    };
    if status != 0 {
        return Err(MacVideoDecoderError::SampleBufferCreate(status));
    }
    let raw_sample =
        NonNull::new(raw_sample).ok_or(MacVideoDecoderError::SampleBufferCreateReturnedNull)?;
    // SAFETY: CMSampleBufferCreateReady returned a +1 retained sample buffer.
    Ok(unsafe { CFRetained::from_raw(raw_sample) })
}

unsafe extern "C-unwind" fn decompression_output_callback(
    output_refcon: *mut c_void,
    source_frame_refcon: *mut c_void,
    status: i32,
    info_flags: VTDecodeInfoFlags,
    image_buffer: *mut CVImageBuffer,
    presentation_time: CMTime,
    _presentation_duration: CMTime,
) {
    if output_refcon.is_null() {
        return;
    }
    // SAFETY: The session retains the stable boxed callback context until
    // invalidation; synchronous decode keeps this reference valid here.
    let callbacks = unsafe { &*output_refcon.cast::<DecoderCallbacks>() };
    if status != 0 {
        callbacks
            .last_callback_status
            .store(status as u64, Ordering::Relaxed);
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if info_flags.contains(VTDecodeInfoFlags::FrameDropped) || image_buffer.is_null() {
        callbacks.frames_dropped.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let Some(image_buffer) = NonNull::new(image_buffer.cast::<CVPixelBuffer>()) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    // SAFETY: The callback receives a live borrowed CVImageBuffer, which is a
    // CoreVideo pixel buffer for this video decode session. Retain it before
    // creating a frame that outlives the callback.
    let pixel_buffer = unsafe { CFRetained::retain(image_buffer) };
    let sequence = u64::try_from(source_frame_refcon.addr()).unwrap_or(u64::MAX);
    let fallback_timestamp = monotonic_arrival_time_ns();
    let frame_result = frame_from_pixel_buffer(
        pixel_buffer,
        "VideoToolbox decoded frame",
        "videotoolbox",
        sequence,
        presentation_time,
        u128::from(fallback_timestamp),
    );
    let Ok((metadata, resource)) = frame_result else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let Ok(frame) = VideoFrame::from_native(metadata, resource) else {
        callbacks.callback_errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    callbacks.frames.push_latest(frame);
    callbacks.frames_decoded.fetch_add(1, Ordering::Relaxed);
}

fn decoder_specification(policy: HardwareAccelerationPolicy) -> CFRetained<CFDictionary> {
    let (key, value) = match policy {
        HardwareAccelerationPolicy::PreferHardware => unsafe {
            (
                kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder,
                CFBoolean::new(true),
            )
        },
        HardwareAccelerationPolicy::RequireHardware => unsafe {
            (
                kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder,
                CFBoolean::new(true),
            )
        },
        HardwareAccelerationPolicy::SoftwareOnly => unsafe {
            (
                kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder,
                CFBoolean::new(false),
            )
        },
    };
    let keys: [&CFString; 1] = [key];
    let values: [&CFType; 1] = [value];
    let dictionary = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    // SAFETY: The dictionary owns its valid retained string keys and CF values.
    unsafe { CFRetained::cast_unchecked(dictionary) }
}

fn destination_image_buffer_attributes(
    pixel_format: MacVideoDecoderOutputPixelFormat,
) -> CFRetained<CFDictionary> {
    let attributes = CFMutableDictionary::<CFString, CFType>::empty();
    let pixel_format = CFNumber::new_i32(pixel_format.core_video_type() as i32);
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    // SAFETY: These are CoreVideo keys and values of the CF types expected by
    // VTDecompressionSessionCreate. The dictionary uses CF retain callbacks.
    unsafe {
        attributes.set(kCVPixelBufferPixelFormatTypeKey, &pixel_format);
        attributes.set(kCVPixelBufferMetalCompatibilityKey, CFBoolean::new(true));
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &iosurface_properties);
        CFRetained::cast_unchecked::<CFDictionary>(attributes)
    }
}

fn query_hardware_acceleration(session: &CFRetained<VTDecompressionSession>) -> Option<bool> {
    let key = unsafe { kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder };
    let mut raw_value: *mut CFType = ptr::null_mut();
    // SAFETY: The live session and output pointer satisfy VTSessionCopyProperty.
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

fn ns_to_cm_time(value: u64) -> Result<CMTime, MacVideoDecoderError> {
    let value = i64::try_from(value).map_err(|_| MacVideoDecoderError::TimestampOutOfRange)?;
    // SAFETY: The nanosecond timescale is positive and value fits in CMTime.
    Ok(unsafe { CMTime::new(value, NANOSECONDS_TIMESCALE) })
}

fn monotonic_arrival_time_ns() -> u64 {
    use std::sync::OnceLock;
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    u64::try_from(ORIGIN.get_or_init(Instant::now).elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacVideoDecoderError {
    FrameQueue(VideoFrameQueueError),
    FormatDescription(i32),
    FormatDescriptionReturnedNull,
    SessionCreate(i32),
    SessionCreateReturnedNull,
    SetRealtime(i32),
    PacketSizeOutOfRange { actual: usize, maximum: usize },
    BlockBufferCreate(i32),
    BlockBufferCreateReturnedNull,
    BlockBufferSegmentCountOutOfRange,
    BlockBufferAppend(i32),
    BlockBufferCopy(i32),
    SampleBufferCreate(i32),
    SampleBufferCreateReturnedNull,
    Decode(i32),
    OutputCallback(i32),
    TimestampOutOfRange,
    SequenceOutOfRange,
    SequenceNotMonotonic,
    TimestampNotMonotonic,
    AlreadyFinished,
}

impl std::fmt::Display for MacVideoDecoderError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "macOS VideoToolbox decoder error: {self:?}")
    }
}

impl std::error::Error for MacVideoDecoderError {}

impl From<VideoFrameQueueError> for MacVideoDecoderError {
    fn from(error: VideoFrameQueueError) -> Self {
        Self::FrameQueue(error)
    }
}
