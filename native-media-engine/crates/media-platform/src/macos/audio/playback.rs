//! CoreAudio HAL playback with bounded, preallocated interleaved F32 buffers.
//!
//! The render callback only copies samples from bounded queues, writes silence
//! for underruns, and updates atomics. It never allocates, logs, waits, or
//! releases a sample allocation.

use std::{
    cell::UnsafeCell,
    ffi::c_void,
    fmt, mem,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering},
    },
};

use coreaudio::audio_unit::{
    AudioUnit, Element, Scope, StreamFormat,
    audio_format::LinearPcmFlags,
    macos_helpers::{audio_unit_from_device_id_uninitialized, get_default_device_id},
    sample_format::SampleFormat,
};
use crossbeam_queue::ArrayQueue;
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioUnitRenderActionFlags, kAudioUnitErr_TooManyFramesToProcess,
    kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitProperty_SetRenderCallback,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp, kAudio_ParamError};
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
        })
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
        }
    }
}

impl std::error::Error for MacAudioPlaybackSubmitError {}

#[derive(Clone, Debug, PartialEq)]
pub enum MacAudioPlaybackError {
    NoDefaultOutputDevice,
    AudioUnit(String),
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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioPlaybackMetrics {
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
    free: ArrayQueue<Vec<f32>>,
}

impl PlaybackBufferPool {
    fn new(buffer_count: usize, samples_per_buffer: usize) -> Result<Self, MacAudioPlaybackError> {
        let free = ArrayQueue::new(buffer_count);
        for _ in 0..buffer_count {
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(samples_per_buffer)
                .map_err(|error| MacAudioPlaybackError::BufferAllocation(error.to_string()))?;
            samples.resize(samples_per_buffer, 0.0);
            if let Err(samples) = free.push(samples) {
                drop(samples);
                return Err(MacAudioPlaybackError::BufferPoolInvariant);
            }
        }
        Ok(Self { free })
    }

    fn recycle(&self, samples: Vec<f32>) {
        if let Err(samples) = self.free.push(samples) {
            // Never free an audio allocation from the realtime callback if an
            // ownership invariant is violated.
            mem::forget(samples);
        }
    }
}

struct QueuedPlaybackBuffer {
    samples: Vec<f32>,
    valid_sample_count: usize,
    sequence: u64,
}

struct PlaybackShared {
    format: AudioFormat,
    channels: usize,
    maximum_frames_per_buffer: usize,
    submission_state: AtomicUsize,
    pool: PlaybackBufferPool,
    ready: ArrayQueue<QueuedPlaybackBuffer>,
    counters: PlaybackCounters,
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

/// A producer-owned, preallocated buffer for CoreAudio playback.
///
/// Samples are cleared when acquired, outside the realtime callback. Fill the
/// frames to submit, then call [`MacAudioPlaybackBuffer::submit`]. Dropping an
/// unsubmitted buffer returns its allocation to the bounded pool.
pub struct MacAudioPlaybackBuffer {
    samples: Option<Vec<f32>>,
    shared: Arc<PlaybackShared>,
}

impl MacAudioPlaybackBuffer {
    pub fn samples_mut(&mut self) -> &mut [f32] {
        self.samples
            .as_deref_mut()
            .expect("playback buffer owns its sample allocation")
    }

    pub fn maximum_frames_per_channel(&self) -> usize {
        self.shared.maximum_frames_per_buffer
    }

    /// Queue the first `frames_per_channel` interleaved frames for playback.
    ///
    /// On any error, `self` is dropped and its allocation is recycled by the
    /// caller thread.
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
        let valid_sample_count = frames_per_channel.checked_mul(self.shared.channels).ok_or(
            MacAudioPlaybackSubmitError::BufferTooLarge {
                requested: frames_per_channel,
                maximum: self.shared.maximum_frames_per_buffer,
            },
        )?;
        let sequence = self
            .shared
            .counters
            .next_sequence
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let queued = QueuedPlaybackBuffer {
            samples: self
                .samples
                .take()
                .expect("playback buffer owns its sample allocation"),
            valid_sample_count,
            sequence,
        };
        match self.shared.ready.push(queued) {
            Ok(()) => {
                self.shared
                    .counters
                    .blocks_submitted
                    .fetch_add(1, Ordering::Relaxed);
                Ok(sequence)
            }
            Err(queued) => {
                self.samples = Some(queued.samples);
                self.shared
                    .counters
                    .queue_overflows
                    .fetch_add(1, Ordering::Relaxed);
                Err(MacAudioPlaybackSubmitError::QueueFull)
            }
        }
    }
}

impl Drop for MacAudioPlaybackBuffer {
    fn drop(&mut self) {
        if let Some(samples) = self.samples.take() {
            self.shared.pool.recycle(samples);
        }
    }
}

struct PlaybackCursor {
    current: Option<QueuedPlaybackBuffer>,
    sample_offset: usize,
}

struct PlaybackCallbackContext {
    shared: Arc<PlaybackShared>,
    cursor: UnsafeCell<PlaybackCursor>,
    callback_active: AtomicBool,
}

struct PlaybackAudioUnitSession {
    unit: Option<AudioUnit>,
    callback_context: Option<Box<PlaybackCallbackContext>>,
    started: bool,
}

impl PlaybackAudioUnitSession {
    fn new(unit: AudioUnit) -> Self {
        Self {
            unit: Some(unit),
            callback_context: None,
            started: false,
        }
    }

    fn unit(&mut self) -> &mut AudioUnit {
        self.unit
            .as_mut()
            .expect("playback session owns its Audio Unit")
    }

    fn install_callback(
        &mut self,
        context: Box<PlaybackCallbackContext>,
    ) -> Result<(), MacAudioPlaybackError> {
        let refcon = (&*context as *const PlaybackCallbackContext)
            .cast_mut()
            .cast::<c_void>();
        let callback = AURenderCallbackStruct {
            inputProc: Some(playback_render_callback),
            inputProcRefCon: refcon,
        };
        self.unit()
            .set_property(
                kAudioUnitProperty_SetRenderCallback,
                Scope::Input,
                Element::Output,
                Some(&callback),
            )
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        self.callback_context = Some(context);
        Ok(())
    }

    fn into_parts(mut self) -> (AudioUnit, Box<PlaybackCallbackContext>) {
        self.started = false;
        (
            self.unit
                .take()
                .expect("playback session owns its Audio Unit"),
            self.callback_context
                .take()
                .expect("started playback session owns its callback"),
        )
    }
}

impl Drop for PlaybackAudioUnitSession {
    fn drop(&mut self) {
        if let Some(mut unit) = self.unit.take() {
            if self.started {
                let _ = unit.stop();
            }
            // Dispose the Audio Unit before releasing the callback context.
            drop(unit);
        }
        self.callback_context.take();
    }
}

/// Native macOS audio output using a HAL Output Audio Unit.
///
/// Playback uses the selected device's native sample rate and channel count.
/// Rate/channel conversion is a separate pipeline stage and is not implied by
/// this sink.
pub struct MacAudioPlayback {
    unit: Option<AudioUnit>,
    callback_context: Option<Box<PlaybackCallbackContext>>,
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
        let mut session = PlaybackAudioUnitSession::new(
            audio_unit_from_device_id_uninitialized(device_id, false)
                .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?,
        );
        let device_format = session
            .unit()
            .stream_format(Scope::Output, Element::Output)
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        validate_device_format(device_format)?;

        let requested_format = StreamFormat {
            sample_rate: device_format.sample_rate,
            sample_format: SampleFormat::F32,
            flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            channels: device_format.channels,
        };
        session
            .unit()
            .set_stream_format(requested_format, Scope::Input, Element::Output)
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        let active_format = session
            .unit()
            .output_stream_format()
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        validate_client_format(active_format, device_format.channels)?;

        let channels = usize::try_from(active_format.channels)
            .map_err(|_| MacAudioPlaybackError::UnsupportedChannelCount(active_format.channels))?;
        let sample_rate = active_format.sample_rate.round() as u32;
        let channel_count = u16::try_from(active_format.channels)
            .map_err(|_| MacAudioPlaybackError::UnsupportedChannelCount(active_format.channels))?;
        let audio_format = AudioFormat::new(sample_rate, channel_count)
            .map_err(|error| MacAudioPlaybackError::AudioContract(error.to_string()))?;
        let maximum_frames = u32::try_from(config.maximum_frames_per_buffer)
            .expect("validated playback frame count fits u32");
        let maximum_samples = config
            .maximum_frames_per_buffer
            .checked_mul(channels)
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        let buffer_count = config
            .queue_capacity
            .checked_add(2)
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        let pool_bytes = maximum_samples
            .checked_mul(mem::size_of::<f32>())
            .and_then(|bytes| bytes.checked_mul(buffer_count))
            .ok_or(MacAudioPlaybackError::BufferSizeOverflow)?;
        if pool_bytes > MAX_POOL_BYTES {
            return Err(MacAudioPlaybackError::BufferPoolTooLarge {
                requested_bytes: pool_bytes,
                maximum_bytes: MAX_POOL_BYTES,
            });
        }
        let pool = PlaybackBufferPool::new(buffer_count, maximum_samples)?;
        let shared = Arc::new(PlaybackShared {
            format: audio_format,
            channels,
            maximum_frames_per_buffer: config.maximum_frames_per_buffer,
            submission_state: AtomicUsize::new(SUBMISSION_CLOSED),
            pool,
            ready: ArrayQueue::new(config.queue_capacity),
            counters: PlaybackCounters::default(),
        });

        session
            .unit()
            .set_property(
                kAudioUnitProperty_MaximumFramesPerSlice,
                Scope::Global,
                Element::Output,
                Some(&maximum_frames),
            )
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        let context = Box::new(PlaybackCallbackContext {
            shared: Arc::clone(&shared),
            cursor: UnsafeCell::new(PlaybackCursor {
                current: None,
                sample_offset: 0,
            }),
            callback_active: AtomicBool::new(false),
        });
        session.install_callback(context)?;
        session
            .unit()
            .initialize()
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        session
            .unit()
            .start()
            .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()))?;
        session.started = true;
        let (unit, callback_context) = session.into_parts();
        shared.submission_state.store(0, Ordering::Release);

        Ok(Self {
            unit: Some(unit),
            callback_context: Some(callback_context),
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
        let Some(mut samples) = self.shared.pool.free.pop() else {
            self.shared
                .counters
                .buffer_starvations
                .fetch_add(1, Ordering::Relaxed);
            return Err(MacAudioPlaybackBufferUnavailable::PoolEmpty);
        };
        samples.fill(0.0);
        Ok(MacAudioPlaybackBuffer {
            samples: Some(samples),
            shared: Arc::clone(&self.shared),
        })
    }

    pub fn metrics(&self) -> MacAudioPlaybackMetrics {
        let counters = &self.shared.counters;
        MacAudioPlaybackMetrics {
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
            queued_blocks: self.shared.ready.len(),
            available_buffers: self.shared.pool.free.len(),
            queue_capacity: self.config.queue_capacity,
            buffer_capacity: self.shared.pool.free.capacity(),
        }
    }

    pub fn stop(&mut self) -> Result<(), MacAudioPlaybackError> {
        self.shared
            .submission_state
            .fetch_or(SUBMISSION_CLOSED, Ordering::AcqRel);
        while self.shared.submission_state.load(Ordering::Acquire) & ACTIVE_SUBMISSIONS_MASK != 0
        {
            std::thread::yield_now();
        }
        let stop_result = if let Some(mut unit) = self.unit.take() {
            let result = unit
                .stop()
                .map_err(|error| MacAudioPlaybackError::AudioUnit(error.to_string()));
            // Dispose the Audio Unit while the callback context remains alive.
            drop(unit);
            result
        } else {
            Ok(())
        };

        if let Some(mut context) = self.callback_context.take() {
            // The Audio Unit was stopped and disposed above, so the render
            // callback can no longer access this state.
            let cursor = context.cursor.get_mut();
            if let Some(current) = cursor.current.take() {
                self.shared.pool.recycle(current.samples);
            }
            cursor.sample_offset = 0;
            drop(context);
        }
        while let Some(queued) = self.shared.ready.pop() {
            self.shared.pool.recycle(queued.samples);
        }
        stop_result
    }
}

impl Drop for MacAudioPlayback {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct CallbackActiveGuard<'a>(&'a AtomicBool);

impl Drop for CallbackActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

unsafe extern "C-unwind" fn playback_render_callback(
    refcon: NonNull<c_void>,
    _action_flags: NonNull<AudioUnitRenderActionFlags>,
    _timestamp: NonNull<AudioTimeStamp>,
    _bus_number: u32,
    frame_count: u32,
    io_data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: PlaybackAudioUnitSession retains this context until after it
    // disposes the Audio Unit and all callbacks have ceased.
    let context = unsafe { &*refcon.as_ptr().cast::<PlaybackCallbackContext>() };
    let counters = &context.shared.counters;
    counters.callbacks.fetch_add(1, Ordering::Relaxed);
    counters
        .last_render_frame_count
        .store(u64::from(frame_count), Ordering::Relaxed);

    if context.callback_active.swap(true, Ordering::Acquire) {
        counters
            .concurrent_callbacks
            .fetch_add(1, Ordering::Relaxed);
        // SAFETY: CoreAudio supplies a writable AudioBufferList for this render
        // call; the helper bounds the number of buffers before walking it.
        unsafe { silence_output_buffers(io_data) };
        return NO_ERROR;
    }
    let _guard = CallbackActiveGuard(&context.callback_active);

    if frame_count > context.shared.maximum_frames_per_buffer as u32 {
        counters.oversized_callbacks.fetch_add(1, Ordering::Relaxed);
        // SAFETY: CoreAudio supplies this callback's writable output list.
        unsafe { silence_output_buffers(io_data) };
        counters
            .last_render_status
            .store(kAudioUnitErr_TooManyFramesToProcess, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    }
    let Some(buffer_list) = (unsafe { io_data.as_mut() }) else {
        counters
            .invalid_output_buffers
            .fetch_add(1, Ordering::Relaxed);
        counters
            .last_render_status
            .store(kAudio_ParamError, Ordering::Relaxed);
        return kAudio_ParamError;
    };
    if buffer_list.mNumberBuffers != 1 {
        // SAFETY: `silence_output_buffers` handles the variable-length buffer
        // list and refuses to walk implausibly large lists.
        unsafe { silence_output_buffers(io_data) };
        counters
            .invalid_output_buffers
            .fetch_add(1, Ordering::Relaxed);
        counters
            .last_render_status
            .store(kAudio_ParamError, Ordering::Relaxed);
        return kAudio_ParamError;
    }

    let output_buffer = &mut buffer_list.mBuffers[0];
    let expected_channels = context.shared.channels as u32;
    let requested_samples = match (frame_count as usize).checked_mul(context.shared.channels) {
        Some(samples) => samples,
        None => {
            counters
                .invalid_output_buffers
                .fetch_add(1, Ordering::Relaxed);
            counters
                .last_render_status
                .store(kAudio_ParamError, Ordering::Relaxed);
            return kAudio_ParamError;
        }
    };
    let requested_bytes = requested_samples.saturating_mul(mem::size_of::<f32>());
    if output_buffer.mNumberChannels != expected_channels
        || output_buffer.mData.is_null()
        || (output_buffer.mDataByteSize as usize) < requested_bytes
    {
        // SAFETY: The callback supplied a writable buffer; clear only its
        // advertised byte range before reporting the format/capacity failure.
        unsafe { silence_output_buffers(io_data) };
        counters
            .invalid_output_buffers
            .fetch_add(1, Ordering::Relaxed);
        counters
            .last_render_status
            .store(kAudio_ParamError, Ordering::Relaxed);
        return kAudio_ParamError;
    }

    // Clear the full CoreAudio-provided buffer first so an underrun always
    // produces silence, including any bytes beyond the requested quantum.
    // SAFETY: `mDataByteSize` is the writable size advertised by CoreAudio.
    unsafe {
        std::ptr::write_bytes(
            output_buffer.mData.cast::<u8>(),
            0,
            output_buffer.mDataByteSize as usize,
        );
    }
    // SAFETY: The byte-size check proves the pointer covers the requested
    // number of aligned native-endian f32 samples for this negotiated format.
    let output = unsafe {
        std::slice::from_raw_parts_mut(output_buffer.mData.cast::<f32>(), requested_samples)
    };
    let mut output_offset = 0;
    let mut underflow = false;
    counters
        .frames_requested
        .fetch_add(u64::from(frame_count), Ordering::Relaxed);

    // The atomic callback guard ensures this is the only concurrent access to
    // the cursor, even if a device unexpectedly invokes the callback on two
    // threads at once.
    // SAFETY: The guard serializes all mutable access to the callback cursor.
    let cursor = unsafe { &mut *context.cursor.get() };
    while output_offset < requested_samples {
        if cursor.current.is_none() {
            cursor.current = context.shared.ready.pop();
            cursor.sample_offset = 0;
            if cursor.current.is_none() {
                underflow = true;
                break;
            }
        }

        let current = cursor
            .current
            .as_mut()
            .expect("current playback block was just checked");
        let available = current
            .valid_sample_count
            .saturating_sub(cursor.sample_offset);
        if available == 0 {
            let completed = cursor
                .current
                .take()
                .expect("completed playback block is present");
            counters.blocks_rendered.fetch_add(1, Ordering::Relaxed);
            counters
                .last_rendered_sequence
                .store(completed.sequence, Ordering::Relaxed);
            context.shared.pool.recycle(completed.samples);
            cursor.sample_offset = 0;
            continue;
        }
        let copied = available.min(requested_samples - output_offset);
        let input_start = cursor.sample_offset;
        let input_end = input_start + copied;
        output[output_offset..output_offset + copied]
            .copy_from_slice(&current.samples[input_start..input_end]);
        output_offset += copied;
        cursor.sample_offset = input_end;
        counters
            .frames_from_queue
            .fetch_add((copied / context.shared.channels) as u64, Ordering::Relaxed);

        if cursor.sample_offset == current.valid_sample_count {
            let completed = cursor
                .current
                .take()
                .expect("completed playback block is present");
            counters.blocks_rendered.fetch_add(1, Ordering::Relaxed);
            counters
                .last_rendered_sequence
                .store(completed.sequence, Ordering::Relaxed);
            context.shared.pool.recycle(completed.samples);
            cursor.sample_offset = 0;
        }
    }

    if underflow {
        let silent_samples = requested_samples - output_offset;
        let silent_frames = silent_samples / context.shared.channels;
        counters
            .frames_silenced
            .fetch_add(silent_frames as u64, Ordering::Relaxed);
        counters.queue_underflows.fetch_add(1, Ordering::Relaxed);
    }
    counters
        .last_render_status
        .store(NO_ERROR, Ordering::Relaxed);
    NO_ERROR
}

unsafe fn silence_output_buffers(io_data: *mut AudioBufferList) {
    let Some(buffer_list) = (unsafe { io_data.as_mut() }) else {
        return;
    };
    let buffer_count = buffer_list.mNumberBuffers as usize;
    if buffer_count > MAX_AUDIO_CHANNELS as usize {
        return;
    }
    // SAFETY: AudioBufferList declares a variable-length tail array with
    // mNumberBuffers entries, allocated by CoreAudio for this callback.
    let buffers = unsafe {
        std::slice::from_raw_parts_mut(
            std::ptr::addr_of_mut!(buffer_list.mBuffers).cast::<AudioBuffer>(),
            buffer_count,
        )
    };
    for buffer in buffers {
        if !buffer.mData.is_null() && buffer.mDataByteSize > 0 {
            // SAFETY: CoreAudio advertises the writable size for each output
            // audio buffer in `mDataByteSize`.
            unsafe {
                std::ptr::write_bytes(buffer.mData.cast::<u8>(), 0, buffer.mDataByteSize as usize);
            }
        }
    }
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
