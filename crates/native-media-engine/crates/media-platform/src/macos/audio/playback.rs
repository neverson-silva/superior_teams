//! CoreAudio AudioQueue playback with bounded, native interleaved F32 buffers.
//!
//! Producers write directly into queue-owned output buffers. The completion
//! callback returns buffers to a bounded pool and re-enqueues a dedicated
//! pre-zeroed silence buffer on underruns. It never allocates, logs, waits, or
//! releases a sample allocation.

use std::{
    ffi::c_void,
    fmt, mem,
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering},
    },
};

use super::super::callback_timing::CallbackDurationHistogram;
use coreaudio::audio_unit::{
    Element, Scope, StreamFormat,
    audio_format::LinearPcmFlags,
    macos_helpers::{audio_unit_from_device_id_uninitialized, get_default_device_id},
    sample_format::SampleFormat,
};
use crossbeam_queue::ArrayQueue;
use objc2_audio_toolbox::{
    AudioQueueAllocateBuffer, AudioQueueBuffer, AudioQueueBufferRef, AudioQueueDispose,
    AudioQueueEnqueueBuffer, AudioQueueNewOutput, AudioQueueRef, AudioQueueSetProperty,
    AudioQueueStart, AudioQueueStop, kAudioQueueProperty_CurrentDevice,
};
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    kAudioDevicePropertyDeviceUID, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal,
};
use objc2_core_audio_types::{
    AudioStreamBasicDescription, kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked,
    kAudioFormatLinearPCM,
};
use objc2_core_foundation::{CFRetained, CFString};
use superiorteams_media_core::audio::AudioFormat;

const DEFAULT_QUEUE_CAPACITY: usize = 8;
const DEFAULT_MAX_FRAMES_PER_BUFFER: usize = 4096;
const MAX_QUEUE_CAPACITY: usize = 64;
const MAX_FRAMES_PER_BUFFER: usize = 32_768;
const MAX_AUDIO_CHANNELS: u32 = 8;
const MAX_POOL_BYTES: usize = 32 * 1024 * 1024;
const NO_ERROR: i32 = 0;
const SUBMISSION_CLOSED: usize = 1 << (usize::BITS - 1);
const ACTIVE_SUBMISSIONS_MASK: usize = !SUBMISSION_CLOSED;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioPlaybackConfig {
    queue_capacity: usize,
    maximum_frames_per_buffer: usize,
    device_id: Option<u32>,
}

impl MacAudioPlaybackConfig {
    pub fn new(
        queue_capacity: usize,
        maximum_frames_per_buffer: usize,
    ) -> Result<Self, MacAudioPlaybackConfigError> {
        if queue_capacity == 0 {
            return Err(MacAudioPlaybackConfigError::ZeroQueueCapacity);
        }
        if queue_capacity > MAX_QUEUE_CAPACITY {
            return Err(MacAudioPlaybackConfigError::QueueCapacityTooLarge {
                requested: queue_capacity,
                maximum: MAX_QUEUE_CAPACITY,
            });
        }
        if maximum_frames_per_buffer == 0 {
            return Err(MacAudioPlaybackConfigError::ZeroFrameLimit);
        }
        if maximum_frames_per_buffer > MAX_FRAMES_PER_BUFFER {
            return Err(MacAudioPlaybackConfigError::FrameLimitTooLarge {
                requested: maximum_frames_per_buffer,
                maximum: MAX_FRAMES_PER_BUFFER,
            });
        }
        Ok(Self {
            queue_capacity,
            maximum_frames_per_buffer,
            device_id: None,
        })
    }

    /// Select an endpoint from the current CoreAudio inventory.
    pub fn with_device_id(mut self, device_id: u32) -> Self {
        self.device_id = Some(device_id);
        self
    }

    pub(crate) fn device_id(self) -> Option<u32> {
        self.device_id
    }

    pub fn queue_capacity(self) -> usize {
        self.queue_capacity
    }

    pub fn maximum_frames_per_buffer(self) -> usize {
        self.maximum_frames_per_buffer
    }
}

impl Default for MacAudioPlaybackConfig {
    fn default() -> Self {
        Self {
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            maximum_frames_per_buffer: DEFAULT_MAX_FRAMES_PER_BUFFER,
            device_id: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacAudioPlaybackConfigError {
    ZeroQueueCapacity,
    QueueCapacityTooLarge { requested: usize, maximum: usize },
    ZeroFrameLimit,
    FrameLimitTooLarge { requested: usize, maximum: usize },
}

impl fmt::Display for MacAudioPlaybackConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroQueueCapacity => formatter.write_str("audio queue capacity must be non-zero"),
            Self::QueueCapacityTooLarge { requested, maximum } => write!(
                formatter,
                "audio queue capacity {requested} exceeds the maximum of {maximum} buffers"
            ),
            Self::ZeroFrameLimit => {
                formatter.write_str("maximum frames per playback buffer must be non-zero")
            }
            Self::FrameLimitTooLarge { requested, maximum } => write!(
                formatter,
                "playback buffer frame limit {requested} exceeds the maximum of {maximum}"
            ),
        }
    }
}

impl std::error::Error for MacAudioPlaybackConfigError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacAudioPlaybackBufferUnavailable {
    Stopped,
    PoolEmpty,
}

impl fmt::Display for MacAudioPlaybackBufferUnavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => formatter.write_str("CoreAudio playback is stopped"),
            Self::PoolEmpty => formatter.write_str("all CoreAudio playback buffers are in use"),
        }
    }
}

impl std::error::Error for MacAudioPlaybackBufferUnavailable {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacAudioPlaybackSubmitError {
    Stopped,
    ZeroFrames,
    BufferTooLarge { requested: usize, maximum: usize },
    QueueFull,
    AudioQueue(i32),
}

impl fmt::Display for MacAudioPlaybackSubmitError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => formatter.write_str("CoreAudio playback is stopped"),
            Self::ZeroFrames => formatter.write_str("playback buffers must contain frames"),
            Self::BufferTooLarge { requested, maximum } => write!(
                formatter,
                "playback buffer has {requested} frames; the maximum is {maximum}"
            ),
            Self::QueueFull => formatter.write_str("CoreAudio playback queue is full"),
            Self::AudioQueue(status) => {
                write!(
                    formatter,
                    "CoreAudio could not enqueue audio (OSStatus {status})"
                )
            }
        }
    }
}

impl std::error::Error for MacAudioPlaybackSubmitError {}

#[derive(Clone, Debug, PartialEq)]
pub enum MacAudioPlaybackError {
    NoDefaultOutputDevice,
    AudioUnit(String),
    AudioQueue {
        operation: &'static str,
        status: i32,
    },
    UnsupportedChannelCount(u32),
    UnsupportedSampleRate(f64),
    UnsupportedStreamFormat {
        sample_format: SampleFormat,
        channels: u32,
        non_interleaved: bool,
    },
    AudioContract(String),
    BufferAllocation(String),
    BufferSizeOverflow,
    BufferPoolTooLarge {
        requested_bytes: usize,
        maximum_bytes: usize,
    },
    BufferPoolInvariant,
}

impl fmt::Display for MacAudioPlaybackError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDefaultOutputDevice => {
                formatter.write_str("CoreAudio has no default output device")
            }
            Self::AudioUnit(error) => write!(formatter, "CoreAudio Audio Unit failed: {error}"),
            Self::AudioQueue { operation, status } => {
                write!(
                    formatter,
                    "CoreAudio failed to {operation} (OSStatus {status})"
                )
            }
            Self::UnsupportedChannelCount(channels) => write!(
                formatter,
                "CoreAudio output channel count {channels} is unsupported"
            ),
            Self::UnsupportedSampleRate(rate) => write!(
                formatter,
                "CoreAudio output sample rate {rate} Hz is unsupported"
            ),
            Self::UnsupportedStreamFormat {
                sample_format,
                channels,
                non_interleaved,
            } => write!(
                formatter,
                "CoreAudio did not accept packed interleaved float32 playback (format {sample_format:?}, channels {channels}, non-interleaved {non_interleaved})"
            ),
            Self::AudioContract(error) => write!(formatter, "invalid common audio format: {error}"),
            Self::BufferAllocation(error) => {
                write!(formatter, "could not allocate playback buffers: {error}")
            }
            Self::BufferSizeOverflow => {
                formatter.write_str("playback buffer sample count overflowed")
            }
            Self::BufferPoolTooLarge {
                requested_bytes,
                maximum_bytes,
            } => write!(
                formatter,
                "playback buffer pool requires {requested_bytes} bytes; the configured maximum is {maximum_bytes}"
            ),
            Self::BufferPoolInvariant => {
                formatter.write_str("CoreAudio playback buffer pool initialization failed")
            }
        }
    }
}

impl std::error::Error for MacAudioPlaybackError {}

#[derive(Default)]
struct PlaybackCounters {
    callback_duration: CallbackDurationHistogram,
    callbacks: AtomicU64,
    frames_requested: AtomicU64,
    frames_from_queue: AtomicU64,
    frames_silenced: AtomicU64,
    blocks_submitted: AtomicU64,
    blocks_rendered: AtomicU64,
    queue_underflows: AtomicU64,
    buffer_starvations: AtomicU64,
    queue_overflows: AtomicU64,
    oversized_callbacks: AtomicU64,
    invalid_output_buffers: AtomicU64,
    concurrent_callbacks: AtomicU64,
    last_render_status: AtomicI32,
    last_render_frame_count: AtomicU64,
    last_rendered_sequence: AtomicU64,
    next_sequence: AtomicU64,
    queued_buffers: AtomicUsize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioPlaybackMetrics {
    pub callback_duration_samples: u64,
    pub callback_duration_p50_ns: u64,
    pub callback_duration_p95_ns: u64,
    pub callback_duration_p99_ns: u64,
    pub callback_duration_max_ns: u64,
    pub callbacks: u64,
    pub frames_requested: u64,
    pub frames_from_queue: u64,
    pub frames_silenced: u64,
    pub blocks_submitted: u64,
    pub blocks_rendered: u64,
    pub queue_underflows: u64,
    pub buffer_starvations: u64,
    pub queue_overflows: u64,
    pub oversized_callbacks: u64,
    pub invalid_output_buffers: u64,
    pub concurrent_callbacks: u64,
    pub last_render_status: i32,
    pub last_render_frame_count: u32,
    pub last_rendered_sequence: u64,
    pub queued_blocks: usize,
    pub available_buffers: usize,
    pub queue_capacity: usize,
    pub buffer_capacity: usize,
}

struct PlaybackBufferPool {
    free: ArrayQueue<usize>,
    accepting: std::sync::atomic::AtomicBool,
}

impl PlaybackBufferPool {
    fn new(buffer_count: usize) -> Self {
        Self {
            free: ArrayQueue::new(buffer_count),
            accepting: std::sync::atomic::AtomicBool::new(true),
        }
    }

    fn recycle(&self, buffer: usize) {
        if !self.accepting.load(Ordering::Acquire) {
            return;
        }
        if self.free.push(buffer).is_err() {
            // AudioQueue retains ownership of every allocated buffer. If our
            // one-owner pool invariant fails, dropping this pointer value is
            // safe and the queue still releases the allocation on disposal.
        }
    }

    fn stop_accepting(&self) {
        self.accepting.store(false, Ordering::Release);
        while self.free.pop().is_some() {}
    }
}

struct PlaybackShared {
    format: AudioFormat,
    channels: usize,
    maximum_frames_per_buffer: usize,
    maximum_samples_per_buffer: usize,
    queue_capacity: usize,
    submission_state: AtomicUsize,
    pool: Arc<PlaybackBufferPool>,
    counters: Arc<PlaybackCounters>,
}

impl PlaybackShared {
    fn begin_producer_operation(&self) -> bool {
        self.submission_state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                if state & SUBMISSION_CLOSED != 0
                    || state & ACTIVE_SUBMISSIONS_MASK == ACTIVE_SUBMISSIONS_MASK
                {
                    None
                } else {
                    Some(state + 1)
                }
            })
            .is_ok()
    }
}

struct SubmissionGuard<'a>(&'a AtomicUsize);

impl Drop for SubmissionGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// A producer-owned lease over an `AudioQueueBuffer` allocation.
///
/// `samples_mut()` exposes the queue's own output memory. Submitting transfers
/// that buffer to CoreAudio; completion returns its pointer to the bounded pool.
pub struct MacAudioPlaybackBuffer {
    buffer: Option<usize>,
    queue: Arc<PlaybackAudioQueueSession>,
    shared: Arc<PlaybackShared>,
}

impl MacAudioPlaybackBuffer {
    pub fn samples_mut(&mut self) -> &mut [f32] {
        let buffer = self
            .buffer
            .expect("playback lease owns an AudioQueue buffer");
        // SAFETY: This lease is the sole owner of the AudioQueue buffer until
        // `submit` transfers it. AudioQueue allocated enough stable storage for
        // the configured sample count, and the queue has not been disposed
        // while this lease retains its session Arc.
        let native = unsafe { &mut *(buffer as *mut AudioQueueBuffer) };
        assert!(
            native.mAudioDataBytesCapacity as usize
                >= self.shared.maximum_samples_per_buffer * mem::size_of::<f32>()
        );
        // SAFETY: The checked capacity covers the full configured interleaved
        // F32 sample range, and this buffer is exclusively leased to the caller.
        unsafe {
            std::slice::from_raw_parts_mut(
                native.mAudioData.as_ptr().cast::<f32>(),
                self.shared.maximum_samples_per_buffer,
            )
        }
    }

    pub fn maximum_frames_per_channel(&self) -> usize {
        self.shared.maximum_frames_per_buffer
    }

    /// Enqueue the first `frames_per_channel` interleaved frames without
    /// copying them into another CoreAudio buffer.
    pub fn submit(mut self, frames_per_channel: usize) -> Result<u64, MacAudioPlaybackSubmitError> {
        if !self.shared.begin_producer_operation() {
            return Err(MacAudioPlaybackSubmitError::Stopped);
        }
        let _submission = SubmissionGuard(&self.shared.submission_state);
        if frames_per_channel == 0 {
            return Err(MacAudioPlaybackSubmitError::ZeroFrames);
        }
        if frames_per_channel > self.shared.maximum_frames_per_buffer {
            return Err(MacAudioPlaybackSubmitError::BufferTooLarge {
                requested: frames_per_channel,
                maximum: self.shared.maximum_frames_per_buffer,
            });
        }
        let sample_count = frames_per_channel.checked_mul(self.shared.channels).ok_or(
            MacAudioPlaybackSubmitError::BufferTooLarge {
                requested: frames_per_channel,
                maximum: self.shared.maximum_frames_per_buffer,
            },
        )?;
        let byte_count = sample_count
            .checked_mul(mem::size_of::<f32>())
            .and_then(|bytes| u32::try_from(bytes).ok())
            .ok_or(MacAudioPlaybackSubmitError::BufferTooLarge {
                requested: frames_per_channel,
                maximum: self.shared.maximum_frames_per_buffer,
            })?;
        let Some(buffer) = self.buffer else {
            return Err(MacAudioPlaybackSubmitError::Stopped);
        };
        let sequence = self
            .shared
            .counters
            .next_sequence
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        if sequence == 0 {
            return Err(MacAudioPlaybackSubmitError::Stopped);
        }

        loop {
            let queued = self.shared.counters.queued_buffers.load(Ordering::Acquire);
            if queued >= self.shared.queue_capacity {
                self.shared
                    .counters
                    .queue_overflows
                    .fetch_add(1, Ordering::Relaxed);
                return Err(MacAudioPlaybackSubmitError::QueueFull);
            }
            if self
                .shared
                .counters
                .queued_buffers
                .compare_exchange_weak(queued, queued + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }

        // SAFETY: This lease exclusively owns the queue buffer until the
        // enqueue call succeeds. AudioQueue reads these fields on playback.
        unsafe {
            let native = &mut *(buffer as *mut AudioQueueBuffer);
            native.mAudioDataByteSize = byte_count;
            native.mUserData = ptr::without_provenance_mut(sequence as usize);
        }
        let status = self.queue.enqueue(buffer);
        if status != NO_ERROR {
            self.shared
                .counters
                .queued_buffers
                .fetch_sub(1, Ordering::AcqRel);
            self.shared
                .counters
                .last_render_status
                .store(status, Ordering::Relaxed);
            return Err(MacAudioPlaybackSubmitError::AudioQueue(status));
        }

        self.buffer = None;
        self.shared
            .counters
            .blocks_submitted
            .fetch_add(1, Ordering::Relaxed);
        Ok(sequence)
    }
}

impl Drop for MacAudioPlaybackBuffer {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            // AudioQueue remains alive through `self.queue`; once stopped, the
            // pool rejects recycling and queue disposal owns the allocation.
            self.shared.pool.recycle(buffer);
        }
    }
}

struct PlaybackCallbackContext {
    pool: Arc<PlaybackBufferPool>,
    counters: Arc<PlaybackCounters>,
    channels: usize,
    maximum_frames_per_buffer: usize,
    silence_buffer: AtomicUsize,
    callbacks_active: AtomicUsize,
}

struct PlaybackAudioQueueSession {
    queue: usize,
    callback_context: Option<Box<PlaybackCallbackContext>>,
    started: std::sync::atomic::AtomicBool,
}

impl PlaybackAudioQueueSession {
    #[allow(clippy::too_many_arguments)]
    fn create(
        device_id: AudioObjectID,
        sample_rate: f64,
        channels: usize,
        maximum_frames_per_buffer: usize,
        maximum_samples_per_buffer: usize,
        producer_buffer_count: usize,
        pool: Arc<PlaybackBufferPool>,
        counters: Arc<PlaybackCounters>,
    ) -> Result<Arc<Self>, MacAudioPlaybackError> {
        let bytes_per_frame = u32::try_from(
            channels
                .checked_mul(mem::size_of::<f32>())
                .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?,
        )
        .map_err(|_| MacAudioPlaybackError::BufferSizeOverflow)?;
        let buffer_bytes = maximum_samples_per_buffer
            .checked_mul(mem::size_of::<f32>())
            .and_then(|bytes| u32::try_from(bytes).ok())
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        let mut stream_description = AudioStreamBasicDescription {
            mSampleRate: sample_rate,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: bytes_per_frame,
            mFramesPerPacket: 1,
            mBytesPerFrame: bytes_per_frame,
            mChannelsPerFrame: channels as u32,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let callback_context = Box::new(PlaybackCallbackContext {
            pool: Arc::clone(&pool),
            counters: Arc::clone(&counters),
            channels,
            maximum_frames_per_buffer,
            silence_buffer: AtomicUsize::new(0),
            callbacks_active: AtomicUsize::new(0),
        });
        let user_data = (&*callback_context as *const PlaybackCallbackContext)
            .cast_mut()
            .cast::<c_void>();
        let mut raw_queue: AudioQueueRef = ptr::null_mut();
        // SAFETY: The format and out handle are writable for this call; the
        // callback context Box stays at a stable address through queue disposal.
        let status = unsafe {
            AudioQueueNewOutput(
                NonNull::from(&mut stream_description),
                Some(audio_queue_output_callback),
                user_data,
                None,
                None,
                0,
                NonNull::from(&mut raw_queue),
            )
        };
        if status != NO_ERROR {
            if !raw_queue.is_null() {
                // SAFETY: CoreAudio returned a queue handle despite reporting
                // creation failure; dispose it before releasing callback data.
                unsafe { AudioQueueDispose(raw_queue, true) };
            }
            return Err(MacAudioPlaybackError::AudioQueue {
                operation: "create output queue",
                status,
            });
        }
        let Some(raw_queue) = NonNull::new(raw_queue) else {
            return Err(MacAudioPlaybackError::AudioQueue {
                operation: "create output queue returned null",
                status: -1,
            });
        };
        let session = Arc::new(Self {
            queue: raw_queue.as_ptr() as usize,
            callback_context: Some(callback_context),
            started: std::sync::atomic::AtomicBool::new(false),
        });

        let uid = audio_device_uid(device_id)?;
        session.set_current_device(&uid)?;
        for _ in 0..producer_buffer_count {
            let buffer = session.allocate_buffer(buffer_bytes)?;
            if pool.free.push(buffer as usize).is_err() {
                return Err(MacAudioPlaybackError::BufferPoolInvariant);
            }
        }
        let silence_buffer = session.allocate_buffer(buffer_bytes)?;
        // SAFETY: The buffer was allocated by this live queue and its capacity
        // is at least the requested size. It is reserved for silence and never
        // leased to producers.
        unsafe {
            let native = &mut *silence_buffer;
            native.mAudioDataByteSize = buffer_bytes;
            native.mUserData = ptr::null_mut();
            ptr::write_bytes(
                native.mAudioData.as_ptr().cast::<u8>(),
                0,
                buffer_bytes as usize,
            );
            session
                .callback_context
                .as_ref()
                .expect("queue session retains callback context")
                .silence_buffer
                .store(silence_buffer as usize, Ordering::Release);
        }
        let status = session.enqueue(silence_buffer as usize);
        if status != NO_ERROR {
            return Err(MacAudioPlaybackError::AudioQueue {
                operation: "enqueue initial silence buffer",
                status,
            });
        }
        let status = session.start();
        if status != NO_ERROR {
            return Err(MacAudioPlaybackError::AudioQueue {
                operation: "start output queue",
                status,
            });
        }
        Ok(session)
    }

    fn queue_ref(&self) -> AudioQueueRef {
        self.queue as AudioQueueRef
    }

    fn set_current_device(&self, uid: &CFRetained<CFString>) -> Result<(), MacAudioPlaybackError> {
        let mut uid_ref = CFRetained::as_ptr(uid).as_ptr();
        let size = u32::try_from(mem::size_of_val(&uid_ref))
            .map_err(|_| MacAudioPlaybackError::BufferSizeOverflow)?;
        // SAFETY: AudioQueue's CurrentDevice property expects a CFStringRef
        // value; `uid_ref` points to that retained value for the duration of
        // the call.
        let status = unsafe {
            AudioQueueSetProperty(
                self.queue_ref(),
                kAudioQueueProperty_CurrentDevice,
                NonNull::from(&mut uid_ref).cast(),
                size,
            )
        };
        if status == NO_ERROR {
            Ok(())
        } else {
            Err(MacAudioPlaybackError::AudioQueue {
                operation: "select output device",
                status,
            })
        }
    }

    fn allocate_buffer(&self, size: u32) -> Result<AudioQueueBufferRef, MacAudioPlaybackError> {
        let mut buffer: AudioQueueBufferRef = ptr::null_mut();
        // SAFETY: The queue is live and the out parameter is writable.
        let status =
            unsafe { AudioQueueAllocateBuffer(self.queue_ref(), size, NonNull::from(&mut buffer)) };
        if status != NO_ERROR {
            return Err(MacAudioPlaybackError::AudioQueue {
                operation: "allocate output buffer",
                status,
            });
        }
        NonNull::new(buffer)
            .map(NonNull::as_ptr)
            .ok_or(MacAudioPlaybackError::AudioQueue {
                operation: "allocate output buffer returned null",
                status: -1,
            })
    }

    fn enqueue(&self, buffer: usize) -> i32 {
        // SAFETY: The queue and buffer are live, and ownership of this buffer
        // has been transferred to CoreAudio for playback.
        unsafe {
            AudioQueueEnqueueBuffer(
                self.queue_ref(),
                buffer as AudioQueueBufferRef,
                0,
                ptr::null(),
            )
        }
    }

    fn start(&self) -> i32 {
        // SAFETY: The queue is live and the null start time requests immediate
        // playback after the pre-enqueued silence buffer.
        let status = unsafe { AudioQueueStart(self.queue_ref(), ptr::null()) };
        if status == NO_ERROR {
            self.started.store(true, Ordering::Release);
        }
        status
    }

    fn stop(&self) -> Result<(), MacAudioPlaybackError> {
        if !self.started.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        // SAFETY: The queue is live. Immediate stop prevents more media from
        // being submitted to the device; callback storage remains alive until
        // `AudioQueueDispose` returns in Drop.
        let status = unsafe { AudioQueueStop(self.queue_ref(), true) };
        if status == NO_ERROR {
            Ok(())
        } else {
            self.started.store(true, Ordering::Release);
            Err(MacAudioPlaybackError::AudioQueue {
                operation: "stop output queue",
                status,
            })
        }
    }
}

impl Drop for PlaybackAudioQueueSession {
    fn drop(&mut self) {
        let queue = self.queue_ref();
        if self.started.swap(false, Ordering::AcqRel) {
            // SAFETY: Drop owns the queue and no producer lease remains. Keep
            // callback_context alive until disposal synchronizes its callbacks.
            unsafe { AudioQueueStop(queue, true) };
        }
        // SAFETY: Drop owns this queue. Dispose synchronously releases all
        // AudioQueueBuffer allocations and prevents later callbacks.
        unsafe { AudioQueueDispose(queue, true) };
        self.callback_context.take();
    }
}

/// Native macOS audio output whose producer fills CoreAudio-owned queue
/// buffers directly. AudioQueue returns a buffer only after playback completes.
pub struct MacAudioPlayback {
    queue: Option<Arc<PlaybackAudioQueueSession>>,
    shared: Arc<PlaybackShared>,
    config: MacAudioPlaybackConfig,
}

impl MacAudioPlayback {
    pub fn start_default(config: MacAudioPlaybackConfig) -> Result<Self, MacAudioPlaybackError> {
        let device_id =
            get_default_device_id(false).ok_or(MacAudioPlaybackError::NoDefaultOutputDevice)?;
        Self::start_with_device_id(device_id, config)
    }

    pub fn start_with_device_id(
        device_id: u32,
        config: MacAudioPlaybackConfig,
    ) -> Result<Self, MacAudioPlaybackError> {
        let mut audio_unit = audio_unit_from_device_id_uninitialized(device_id, false)
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        let device_format = audio_unit
            .stream_format(Scope::Output, Element::Output)
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        validate_device_format(device_format)?;
        let requested_format = StreamFormat {
            sample_rate: device_format.sample_rate,
            sample_format: SampleFormat::F32,
            flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            channels: device_format.channels,
        };
        audio_unit
            .set_stream_format(requested_format, Scope::Input, Element::Output)
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        let active_format = audio_unit
            .output_stream_format()
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        validate_client_format(active_format, device_format.channels)?;
        drop(audio_unit);

        let channels = usize::try_from(active_format.channels)
            .map_err(|_| MacAudioPlaybackError::UnsupportedChannelCount(active_format.channels))?;
        let sample_rate = active_format.sample_rate.round() as u32;
        let channel_count = u16::try_from(active_format.channels)
            .map_err(|_| MacAudioPlaybackError::UnsupportedChannelCount(active_format.channels))?;
        let audio_format = AudioFormat::new(sample_rate, channel_count)
            .map_err(|error| MacAudioPlaybackError::AudioContract(error.to_string()))?;
        let maximum_samples = config
            .maximum_frames_per_buffer
            .checked_mul(channels)
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        let producer_buffer_count = config
            .queue_capacity
            .checked_add(2)
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        let total_buffer_count = producer_buffer_count
            .checked_add(1)
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        let pool_bytes = maximum_samples
            .checked_mul(mem::size_of::<f32>())
            .and_then(|bytes| bytes.checked_mul(total_buffer_count))
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        if pool_bytes > MAX_POOL_BYTES {
            return Err(MacAudioPlaybackError::BufferPoolTooLarge {
                requested_bytes: pool_bytes,
                maximum_bytes: MAX_POOL_BYTES,
            });
        }

        let pool = Arc::new(PlaybackBufferPool::new(producer_buffer_count));
        let counters = Arc::new(PlaybackCounters::default());
        let shared = Arc::new(PlaybackShared {
            format: audio_format,
            channels,
            maximum_frames_per_buffer: config.maximum_frames_per_buffer,
            maximum_samples_per_buffer: maximum_samples,
            queue_capacity: config.queue_capacity,
            submission_state: AtomicUsize::new(SUBMISSION_CLOSED),
            pool: Arc::clone(&pool),
            counters: Arc::clone(&counters),
        });
        let queue = PlaybackAudioQueueSession::create(
            device_id,
            active_format.sample_rate,
            channels,
            config.maximum_frames_per_buffer,
            maximum_samples,
            producer_buffer_count,
            pool,
            counters,
        )?;
        shared.submission_state.store(0, Ordering::Release);

        Ok(Self {
            queue: Some(queue),
            shared,
            config,
        })
    }

    pub fn format(&self) -> AudioFormat {
        self.shared.format
    }

    pub fn maximum_frames_per_buffer(&self) -> usize {
        self.shared.maximum_frames_per_buffer
    }

    pub fn try_acquire_buffer(
        &self,
    ) -> Result<MacAudioPlaybackBuffer, MacAudioPlaybackBufferUnavailable> {
        if !self.shared.begin_producer_operation() {
            return Err(MacAudioPlaybackBufferUnavailable::Stopped);
        }
        let _operation = SubmissionGuard(&self.shared.submission_state);
        let Some(queue) = self.queue.as_ref().cloned() else {
            return Err(MacAudioPlaybackBufferUnavailable::Stopped);
        };
        let Some(buffer) = self.shared.pool.free.pop() else {
            self.shared
                .counters
                .buffer_starvations
                .fetch_add(1, Ordering::Relaxed);
            return Err(MacAudioPlaybackBufferUnavailable::PoolEmpty);
        };
        Ok(MacAudioPlaybackBuffer {
            buffer: Some(buffer),
            queue,
            shared: Arc::clone(&self.shared),
        })
    }

    pub fn metrics(&self) -> MacAudioPlaybackMetrics {
        let counters = &self.shared.counters;
        let callback_duration = counters.callback_duration.snapshot();
        MacAudioPlaybackMetrics {
            callback_duration_samples: callback_duration.samples,
            callback_duration_p50_ns: callback_duration.p50_ns,
            callback_duration_p95_ns: callback_duration.p95_ns,
            callback_duration_p99_ns: callback_duration.p99_ns,
            callback_duration_max_ns: callback_duration.maximum_ns,
            callbacks: counters.callbacks.load(Ordering::Relaxed),
            frames_requested: counters.frames_requested.load(Ordering::Relaxed),
            frames_from_queue: counters.frames_from_queue.load(Ordering::Relaxed),
            frames_silenced: counters.frames_silenced.load(Ordering::Relaxed),
            blocks_submitted: counters.blocks_submitted.load(Ordering::Relaxed),
            blocks_rendered: counters.blocks_rendered.load(Ordering::Relaxed),
            queue_underflows: counters.queue_underflows.load(Ordering::Relaxed),
            buffer_starvations: counters.buffer_starvations.load(Ordering::Relaxed),
            queue_overflows: counters.queue_overflows.load(Ordering::Relaxed),
            oversized_callbacks: counters.oversized_callbacks.load(Ordering::Relaxed),
            invalid_output_buffers: counters.invalid_output_buffers.load(Ordering::Relaxed),
            concurrent_callbacks: counters.concurrent_callbacks.load(Ordering::Relaxed),
            last_render_status: counters.last_render_status.load(Ordering::Relaxed),
            last_render_frame_count: counters.last_render_frame_count.load(Ordering::Relaxed)
                as u32,
            last_rendered_sequence: counters.last_rendered_sequence.load(Ordering::Relaxed),
            queued_blocks: counters.queued_buffers.load(Ordering::Relaxed),
            available_buffers: self.shared.pool.free.len(),
            queue_capacity: self.config.queue_capacity,
            buffer_capacity: self.shared.pool.free.capacity(),
        }
    }

    pub fn stop(&mut self) -> Result<(), MacAudioPlaybackError> {
        self.shared
            .submission_state
            .fetch_or(SUBMISSION_CLOSED, Ordering::AcqRel);
        while self.shared.submission_state.load(Ordering::Acquire) & ACTIVE_SUBMISSIONS_MASK != 0 {
            std::thread::yield_now();
        }
        self.shared.pool.stop_accepting();
        self.queue.take().map_or(Ok(()), |queue| queue.stop())
    }
}

impl Drop for MacAudioPlayback {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct CallbackActiveGuard<'a>(&'a AtomicUsize);

impl Drop for CallbackActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

unsafe extern "C-unwind" fn audio_queue_output_callback(
    user_data: *mut c_void,
    queue: AudioQueueRef,
    buffer: AudioQueueBufferRef,
) {
    if user_data.is_null() || buffer.is_null() {
        return;
    }
    // SAFETY: The callback context Box remains alive until AudioQueueDispose
    // has synchronously stopped all callbacks.
    let context = unsafe { &*user_data.cast::<PlaybackCallbackContext>() };
    let _callback_duration = context.counters.callback_duration.measure();
    let active = context.callbacks_active.fetch_add(1, Ordering::Acquire);
    let _active_guard = CallbackActiveGuard(&context.callbacks_active);
    let counters = &context.counters;
    counters.callbacks.fetch_add(1, Ordering::Relaxed);
    if active > 0 {
        counters
            .concurrent_callbacks
            .fetch_add(1, Ordering::Relaxed);
    }

    // SAFETY: AudioQueue returns a live buffer that it has finished reading.
    let native = unsafe { &mut *buffer };
    let silence_buffer = context.silence_buffer.load(Ordering::Acquire);
    if buffer as usize == silence_buffer {
        let capacity = native.mAudioDataBytesCapacity as usize;
        let frame_bytes = context.channels * mem::size_of::<f32>();
        let frames = capacity.checked_div(frame_bytes).unwrap_or_default();
        counters
            .frames_requested
            .fetch_add(frames as u64, Ordering::Relaxed);
        counters
            .frames_silenced
            .fetch_add(frames as u64, Ordering::Relaxed);
        if counters.queued_buffers.load(Ordering::Acquire) == 0 {
            counters.queue_underflows.fetch_add(1, Ordering::Relaxed);
        }
        counters
            .last_render_frame_count
            .store(frames as u64, Ordering::Relaxed);
        // The reserved silence buffer was zeroed before the queue started and
        // is never exposed to producers. Reuse it unchanged to avoid touching
        // the full sample allocation on every underrun callback.
        // SAFETY: AudioQueue invoked its output callback for this live buffer;
        // re-enqueueing the reserved silence buffer keeps an empty output stream
        // silent without writing into the device's separate render buffer.
        let status = unsafe { AudioQueueEnqueueBuffer(queue, buffer, 0, ptr::null()) };
        counters.last_render_status.store(status, Ordering::Relaxed);
        return;
    }

    let frame_bytes = context.channels.saturating_mul(mem::size_of::<f32>());
    let byte_count = native.mAudioDataByteSize as usize;
    let capacity = native.mAudioDataBytesCapacity as usize;
    if frame_bytes == 0
        || byte_count == 0
        || byte_count > capacity
        || !byte_count.is_multiple_of(frame_bytes)
    {
        counters
            .invalid_output_buffers
            .fetch_add(1, Ordering::Relaxed);
        counters.last_render_status.store(
            objc2_audio_toolbox::kAudioQueueErr_InvalidBuffer,
            Ordering::Relaxed,
        );
        counters.queued_buffers.fetch_sub(1, Ordering::AcqRel);
        native.mAudioDataByteSize = 0;
        native.mUserData = ptr::null_mut();
        context.pool.recycle(buffer as usize);
        return;
    }
    let frames = byte_count / frame_bytes;
    if frames > context.maximum_frames_per_buffer {
        counters.oversized_callbacks.fetch_add(1, Ordering::Relaxed);
        counters.last_render_status.store(
            objc2_audio_toolbox::kAudioQueueErr_InvalidBuffer,
            Ordering::Relaxed,
        );
        counters.queued_buffers.fetch_sub(1, Ordering::AcqRel);
        native.mAudioDataByteSize = 0;
        native.mUserData = ptr::null_mut();
        context.pool.recycle(buffer as usize);
        return;
    }

    let sequence = u64::try_from(native.mUserData.addr()).unwrap_or_default();
    counters
        .frames_requested
        .fetch_add(frames as u64, Ordering::Relaxed);
    counters
        .frames_from_queue
        .fetch_add(frames as u64, Ordering::Relaxed);
    counters.blocks_rendered.fetch_add(1, Ordering::Relaxed);
    counters
        .last_rendered_sequence
        .store(sequence, Ordering::Relaxed);
    counters
        .last_render_frame_count
        .store(frames as u64, Ordering::Relaxed);
    counters.queued_buffers.fetch_sub(1, Ordering::AcqRel);
    counters
        .last_render_status
        .store(NO_ERROR, Ordering::Relaxed);
    native.mAudioDataByteSize = 0;
    native.mUserData = ptr::null_mut();
    context.pool.recycle(buffer as usize);
}

fn audio_device_uid(
    device_id: AudioObjectID,
) -> Result<CFRetained<CFString>, MacAudioPlaybackError> {
    let mut address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyDeviceUID,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut uid: *const CFString = ptr::null();
    let mut data_size = mem::size_of::<*const CFString>() as u32;
    // SAFETY: CoreAudio writes the CFString reference and actual byte size to
    // the supplied storage for the documented device UID property.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device_id,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            NonNull::from(&mut data_size),
            NonNull::from(&mut uid).cast(),
        )
    };
    if status != NO_ERROR {
        return Err(MacAudioPlaybackError::AudioQueue {
            operation: "read output device UID",
            status,
        });
    }
    let uid = NonNull::new(uid.cast_mut()).ok_or(MacAudioPlaybackError::AudioQueue {
        operation: "read output device UID returned null",
        status: -1,
    })?;
    // SAFETY: The AudioObject property returned a live CoreFoundation string;
    // retain it before setting the queue's CurrentDevice property.
    Ok(unsafe { CFRetained::retain(uid) })
}

fn validate_device_format(format: StreamFormat) -> Result<(), MacAudioPlaybackError> {
    if format.channels == 0 || format.channels > MAX_AUDIO_CHANNELS {
        return Err(MacAudioPlaybackError::UnsupportedChannelCount(
            format.channels,
        ));
    }
    if !format.sample_rate.is_finite()
        || format.sample_rate < 8_000.0
        || format.sample_rate > 384_000.0
    {
        return Err(MacAudioPlaybackError::UnsupportedSampleRate(
            format.sample_rate,
        ));
    }
    Ok(())
}

fn validate_client_format(
    format: StreamFormat,
    expected_channels: u32,
) -> Result<(), MacAudioPlaybackError> {
    if format.sample_format != SampleFormat::F32
        || !format.flags.contains(LinearPcmFlags::IS_FLOAT)
        || !format.flags.contains(LinearPcmFlags::IS_PACKED)
        || format.flags.contains(LinearPcmFlags::IS_NON_INTERLEAVED)
        || format.channels != expected_channels
    {
        return Err(MacAudioPlaybackError::UnsupportedStreamFormat {
            sample_format: format.sample_format,
            channels: format.channels,
            non_interleaved: format.flags.contains(LinearPcmFlags::IS_NON_INTERLEAVED),
        });
    }
    if !format.sample_rate.is_finite()
        || format.sample_rate < 8_000.0
        || format.sample_rate > 384_000.0
    {
        return Err(MacAudioPlaybackError::UnsupportedSampleRate(
            format.sample_rate,
        ));
    }
    Ok(())
}
