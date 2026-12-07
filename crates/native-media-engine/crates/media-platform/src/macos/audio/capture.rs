//! CoreAudio microphone capture using the HAL Output Audio Unit.
//!
//! All sample storage is allocated before the Audio Unit starts. The callback
//! only renders into a pooled buffer and attempts bounded queue operations; it
//! never logs, allocates, blocks on a mutex, or asks macOS for permission.

use std::{
    ffi::c_void,
    fmt, mem,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use super::super::callback_timing::CallbackDurationHistogram;
use coreaudio::audio_unit::{
    AudioUnit, Element, Scope, StreamFormat,
    audio_format::LinearPcmFlags,
    macos_helpers::{audio_unit_from_device_id_uninitialized, get_default_device_id},
    sample_format::SampleFormat,
};
use crossbeam_queue::ArrayQueue;
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioUnitRender, AudioUnitRenderActionFlags,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitErr_TooManyFramesToProcess,
    kAudioUnitProperty_MaximumFramesPerSlice,
};
use objc2_core_audio::{AudioConvertHostTimeToNanos, AudioGetCurrentHostTime};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp, AudioTimeStampFlags};
use superiorteams_media_core::audio::{AudioBlockMetadata, AudioFormat};

const DEFAULT_QUEUE_CAPACITY: usize = 8;
const DEFAULT_MAX_FRAMES_PER_CALLBACK: usize = 4096;
const MAX_QUEUE_CAPACITY: usize = 64;
const MAX_FRAMES_PER_CALLBACK: usize = 32_768;
const MAX_AUDIO_CHANNELS: u32 = 8;
const NO_ERROR: i32 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioCaptureConfig {
    queue_capacity: usize,
    maximum_frames_per_callback: usize,
    device_id: Option<u32>,
}

impl MacAudioCaptureConfig {
    pub fn new(
        queue_capacity: usize,
        maximum_frames_per_callback: usize,
    ) -> Result<Self, MacAudioCaptureConfigError> {
        if queue_capacity == 0 {
            return Err(MacAudioCaptureConfigError::ZeroQueueCapacity);
        }
        if queue_capacity > MAX_QUEUE_CAPACITY {
            return Err(MacAudioCaptureConfigError::QueueCapacityTooLarge {
                requested: queue_capacity,
                maximum: MAX_QUEUE_CAPACITY,
            });
        }
        if maximum_frames_per_callback == 0 {
            return Err(MacAudioCaptureConfigError::ZeroFrameLimit);
        }
        if maximum_frames_per_callback > MAX_FRAMES_PER_CALLBACK {
            return Err(MacAudioCaptureConfigError::FrameLimitTooLarge {
                requested: maximum_frames_per_callback,
                maximum: MAX_FRAMES_PER_CALLBACK,
            });
        }
        Ok(Self {
            queue_capacity,
            maximum_frames_per_callback,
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

    pub fn maximum_frames_per_callback(self) -> usize {
        self.maximum_frames_per_callback
    }
}

impl Default for MacAudioCaptureConfig {
    fn default() -> Self {
        Self {
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            maximum_frames_per_callback: DEFAULT_MAX_FRAMES_PER_CALLBACK,
            device_id: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacAudioCaptureConfigError {
    ZeroQueueCapacity,
    QueueCapacityTooLarge { requested: usize, maximum: usize },
    ZeroFrameLimit,
    FrameLimitTooLarge { requested: usize, maximum: usize },
}

impl fmt::Display for MacAudioCaptureConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroQueueCapacity => formatter.write_str("audio queue capacity must be non-zero"),
            Self::QueueCapacityTooLarge { requested, maximum } => write!(
                formatter,
                "audio queue capacity {requested} exceeds the maximum of {maximum} buffers"
            ),
            Self::ZeroFrameLimit => {
                formatter.write_str("maximum frames per audio callback must be non-zero")
            }
            Self::FrameLimitTooLarge { requested, maximum } => write!(
                formatter,
                "audio callback frame limit {requested} exceeds the maximum of {maximum}"
            ),
        }
    }
}

impl std::error::Error for MacAudioCaptureConfigError {}

/// A captured CoreAudio block whose sample allocation returns to the bounded
/// pool when the consumer drops it.
pub struct MacAudioBlock {
    metadata: AudioBlockMetadata,
    samples: Option<Vec<f32>>,
    valid_sample_count: usize,
    pool: Arc<AudioBufferPool>,
}

impl MacAudioBlock {
    pub fn metadata(&self) -> AudioBlockMetadata {
        self.metadata
    }

    pub fn samples(&self) -> &[f32] {
        &self
            .samples
            .as_deref()
            .expect("audio block owns its sample buffer")[..self.valid_sample_count]
    }
}

impl fmt::Debug for MacAudioBlock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MacAudioBlock")
            .field("metadata", &self.metadata)
            .field("valid_sample_count", &self.valid_sample_count)
            .finish_non_exhaustive()
    }
}

impl Drop for MacAudioBlock {
    fn drop(&mut self) {
        if let Some(samples) = self.samples.take() {
            self.pool.recycle(samples);
        }
    }
}

struct AudioBufferPool {
    free: ArrayQueue<Vec<f32>>,
}

impl AudioBufferPool {
    fn new(buffer_count: usize, samples_per_buffer: usize) -> Result<Self, MacAudioCaptureError> {
        let free = ArrayQueue::new(buffer_count);
        for _ in 0..buffer_count {
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(samples_per_buffer)
                .map_err(|error| MacAudioCaptureError::BufferAllocation(error.to_string()))?;
            samples.resize(samples_per_buffer, 0.0);
            if let Err(samples) = free.push(samples) {
                drop(samples);
                return Err(MacAudioCaptureError::BufferPoolInvariant);
            }
        }
        Ok(Self { free })
    }

    fn recycle(&self, samples: Vec<f32>) {
        // Each allocation has exactly one owner, so the queue has at least one
        // vacant slot whenever a block is returned.
        if let Err(samples) = self.free.push(samples) {
            // Avoid freeing an audio allocation on the realtime callback if an
            // internal ownership invariant is ever violated.
            mem::forget(samples);
        }
    }
}

#[derive(Default)]
struct CaptureCounters {
    callback_duration: CallbackDurationHistogram,
    callbacks: AtomicU64,
    frames_rendered: AtomicU64,
    blocks_queued: AtomicU64,
    buffer_starvations: AtomicU64,
    queue_overflows: AtomicU64,
    render_failures: AtomicU64,
    oversized_callbacks: AtomicU64,
    timestamp_fallbacks: AtomicU64,
    last_render_status: AtomicI32,
    last_render_bus_number: AtomicU64,
    last_render_frame_count: AtomicU64,
    sequence: AtomicU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioCaptureMetrics {
    pub callback_duration_samples: u64,
    pub callback_duration_p50_ns: u64,
    pub callback_duration_p95_ns: u64,
    pub callback_duration_p99_ns: u64,
    pub callback_duration_max_ns: u64,
    pub callbacks: u64,
    pub frames_rendered: u64,
    pub blocks_queued: u64,
    pub buffer_starvations: u64,
    pub queue_overflows: u64,
    pub render_failures: u64,
    pub oversized_callbacks: u64,
    pub timestamp_fallbacks: u64,
    pub last_render_status: i32,
    pub last_render_bus_number: u32,
    pub last_render_frame_count: u32,
    pub queued_blocks: usize,
    pub available_buffers: usize,
    pub buffer_capacity: usize,
    /// True after macOS reports microphone permission revoked during capture.
    pub permission_revoked: bool,
}

struct CallbackContext {
    audio_unit: objc2_audio_toolbox::AudioUnit,
    audio_format: AudioFormat,
    channels: u32,
    maximum_frames: u32,
    pool: Arc<AudioBufferPool>,
    ready: Arc<ArrayQueue<MacAudioBlock>>,
    counters: Arc<CaptureCounters>,
    capture_enabled: Arc<AtomicBool>,
}

struct AudioUnitSession {
    unit: Option<AudioUnit>,
    callback_context: Option<Box<CallbackContext>>,
    started: bool,
}

struct CaptureQueues<'a> {
    pool: &'a Arc<AudioBufferPool>,
    ready: &'a Arc<ArrayQueue<MacAudioBlock>>,
    counters: &'a Arc<CaptureCounters>,
    audio_format: AudioFormat,
}

impl CaptureQueues<'_> {
    fn enqueue(&self, samples: Vec<f32>, sample_count: usize, frame_count: u32, timestamp_ns: u64) {
        let counters = self.counters;
        let block = MacAudioBlock {
            metadata: AudioBlockMetadata {
                sequence: counters.sequence.fetch_add(1, Ordering::Relaxed) + 1,
                timestamp_ns,
                clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
                format: self.audio_format,
                frames_per_channel: frame_count as usize,
            },
            samples: Some(samples),
            valid_sample_count: sample_count,
            pool: Arc::clone(self.pool),
        };
        counters
            .frames_rendered
            .fetch_add(u64::from(frame_count), Ordering::Relaxed);
        match self.ready.push(block) {
            Ok(()) => {
                counters.blocks_queued.fetch_add(1, Ordering::Relaxed);
            }
            Err(block) => {
                counters.queue_overflows.fetch_add(1, Ordering::Relaxed);
                // Recycle directly so the realtime callback cannot free the Vec.
                let mut block = block;
                if let Some(samples) = block.samples.take() {
                    block.pool.recycle(samples);
                }
            }
        }
    }
}

impl AudioUnitSession {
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
            .expect("Audio Unit session owns its unit")
    }

    fn install_callback(
        &mut self,
        context: Box<CallbackContext>,
    ) -> Result<(), MacAudioCaptureError> {
        let refcon = (&*context as *const CallbackContext)
            .cast_mut()
            .cast::<c_void>();
        let callback = AURenderCallbackStruct {
            inputProc: Some(audio_input_callback),
            inputProcRefCon: refcon,
        };
        self.unit()
            .set_property(
                kAudioOutputUnitProperty_SetInputCallback,
                Scope::Global,
                Element::Output,
                Some(&callback),
            )
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        self.callback_context = Some(context);
        Ok(())
    }

    fn into_parts(mut self) -> (AudioUnit, Box<CallbackContext>) {
        self.started = false;
        (
            self.unit.take().expect("Audio Unit session owns its unit"),
            self.callback_context
                .take()
                .expect("started session owns its callback"),
        )
    }
}

impl Drop for AudioUnitSession {
    fn drop(&mut self) {
        if let Some(mut unit) = self.unit.take() {
            if self.started {
                let _ = unit.stop();
            }
            // AudioUnit disposal removes its callback before its refcon is
            // released below.
            drop(unit);
        }
        self.callback_context.take();
    }
}

/// CoreAudio microphone input using the selected HAL device and a native
/// Audio Unit. Use `request_microphone_access` before startup if TCC is undecided.
pub struct MacAudioCapture {
    unit: Option<AudioUnit>,
    callback_context: Option<Box<CallbackContext>>,
    pool: Arc<AudioBufferPool>,
    ready: Arc<ArrayQueue<MacAudioBlock>>,
    counters: Arc<CaptureCounters>,
    config: MacAudioCaptureConfig,
    format: AudioFormat,
    capture_enabled: Arc<AtomicBool>,
    permission_monitor_stop: Arc<AtomicBool>,
    permission_monitor: Option<JoinHandle<()>>,
}

impl MacAudioCapture {
    pub fn start_default(config: MacAudioCaptureConfig) -> Result<Self, MacAudioCaptureError> {
        let device_id =
            get_default_device_id(true).ok_or(MacAudioCaptureError::NoDefaultInputDevice)?;
        Self::start_with_device_id(device_id, config)
    }

    pub fn start_with_device_id(
        device_id: u32,
        config: MacAudioCaptureConfig,
    ) -> Result<Self, MacAudioCaptureError> {
        let authorization = super::microphone_authorization_label();
        if authorization != "authorized" {
            return Err(MacAudioCaptureError::MicrophonePermission(authorization));
        }
        Self::start_device(device_id, config, true)
    }

    /// Start capture from an already-authorized native audio endpoint.
    ///
    /// This is only used by the system-audio adapter after CoreAudio has
    /// created a process tap and its private aggregate input device. It must
    /// not be used for physical microphone devices because it bypasses the
    /// AVFoundation microphone authorization check.
    pub(super) fn start_system_audio_device(
        device_id: u32,
        config: MacAudioCaptureConfig,
    ) -> Result<Self, MacAudioCaptureError> {
        // The aggregate tap device is read through the same HAL Audio Unit
        // path as microphone capture. AudioUnitRender writes directly into a
        // preallocated pooled buffer, avoiding a copy from borrowed CoreAudio
        // callback storage.
        Self::start_device(device_id, config, false)
    }

    fn start_device(
        device_id: u32,
        config: MacAudioCaptureConfig,
        monitor_microphone_permission: bool,
    ) -> Result<Self, MacAudioCaptureError> {
        let mut session = AudioUnitSession::new(
            audio_unit_from_device_id_uninitialized(device_id, true)
                .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?,
        );
        // AUHAL bus 1 exposes the physical device format on input scope.
        // `input_stream_format()` reads the client-facing output scope and can
        // still contain the unit's default format before we configure it.
        let device_format = session
            .unit()
            .stream_format(Scope::Input, Element::Input)
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        if device_format.channels == 0 || device_format.channels > MAX_AUDIO_CHANNELS {
            return Err(MacAudioCaptureError::UnsupportedChannelCount(
                device_format.channels,
            ));
        }
        if !device_format.sample_rate.is_finite()
            || device_format.sample_rate < 8_000.0
            || device_format.sample_rate > 384_000.0
        {
            return Err(MacAudioCaptureError::UnsupportedSampleRate(
                device_format.sample_rate,
            ));
        }

        // Keep the hardware rate and channel count, while asking the HAL unit
        // for packed interleaved float32 at its client boundary.
        let requested_format = StreamFormat {
            sample_rate: device_format.sample_rate,
            sample_format: SampleFormat::F32,
            flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            channels: device_format.channels,
        };
        session
            .unit()
            .set_stream_format(requested_format, Scope::Output, Element::Input)
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        let active_format = session
            .unit()
            .input_stream_format()
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        if active_format.sample_format != SampleFormat::F32
            || !active_format.flags.contains(LinearPcmFlags::IS_FLOAT)
            || active_format
                .flags
                .contains(LinearPcmFlags::IS_NON_INTERLEAVED)
            || active_format.channels != device_format.channels
        {
            return Err(MacAudioCaptureError::UnsupportedStreamFormat {
                sample_format: active_format.sample_format,
                channels: active_format.channels,
                non_interleaved: active_format
                    .flags
                    .contains(LinearPcmFlags::IS_NON_INTERLEAVED),
            });
        }
        if !active_format.sample_rate.is_finite()
            || active_format.sample_rate < 8_000.0
            || active_format.sample_rate > 384_000.0
        {
            return Err(MacAudioCaptureError::UnsupportedSampleRate(
                active_format.sample_rate,
            ));
        }

        let sample_rate = active_format.sample_rate.round() as u32;
        let channel_count = u16::try_from(active_format.channels)
            .map_err(|_| MacAudioCaptureError::UnsupportedChannelCount(active_format.channels))?;
        let audio_format = AudioFormat::new(sample_rate, channel_count)
            .map_err(|error| MacAudioCaptureError::AudioContract(error.to_string()))?;
        let maximum_frames = u32::try_from(config.maximum_frames_per_callback)
            .expect("validated callback frame count fits u32");
        let maximum_samples = config
            .maximum_frames_per_callback
            .checked_mul(active_format.channels as usize)
            .ok_or(MacAudioCaptureError::BufferSizeOverflow)?;
        let pool = Arc::new(AudioBufferPool::new(
            config.queue_capacity,
            maximum_samples,
        )?);
        let ready = Arc::new(ArrayQueue::new(config.queue_capacity));
        let counters = Arc::new(CaptureCounters::default());
        let capture_enabled = Arc::new(AtomicBool::new(true));
        let permission_monitor_stop = Arc::new(AtomicBool::new(false));

        session
            .unit()
            .set_property(
                kAudioUnitProperty_MaximumFramesPerSlice,
                Scope::Global,
                Element::Output,
                Some(&maximum_frames),
            )
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;

        let context = Box::new(CallbackContext {
            audio_unit: *session.unit().as_ref(),
            audio_format,
            channels: active_format.channels,
            maximum_frames,
            pool: Arc::clone(&pool),
            ready: Arc::clone(&ready),
            counters: Arc::clone(&counters),
            capture_enabled: Arc::clone(&capture_enabled),
        });
        session.install_callback(context)?;
        session
            .unit()
            .initialize()
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        if inject_startup_failure_after_initialize() {
            return Err(MacAudioCaptureError::AudioUnit(
                "injected startup failure after AudioUnit initialization".to_owned(),
            ));
        }
        session
            .unit()
            .start()
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        session.started = true;
        let (unit, callback_context) = session.into_parts();

        let mut capture = Self {
            unit: Some(unit),
            callback_context: Some(callback_context),
            pool,
            ready,
            counters,
            config,
            format: audio_format,
            capture_enabled: Arc::clone(&capture_enabled),
            permission_monitor_stop: Arc::clone(&permission_monitor_stop),
            permission_monitor: None,
        };

        if monitor_microphone_permission {
            let enabled = Arc::clone(&capture_enabled);
            let stop = Arc::clone(&permission_monitor_stop);
            let monitor = thread::Builder::new()
                .name("mac-microphone-tcc-monitor".into())
                .spawn(move || {
                    const POLL_INTERVAL: Duration = Duration::from_millis(100);
                    while !stop.load(Ordering::Acquire) {
                        if super::microphone_authorization_label() != "authorized" {
                            // This single atomic is both the callback gate
                            // and the observable revocation state.
                            enabled.store(false, Ordering::Release);
                            break;
                        }
                        thread::sleep(POLL_INTERVAL);
                    }
                });
            match monitor {
                Ok(monitor) => capture.permission_monitor = Some(monitor),
                Err(error) => {
                    let _ = capture.stop();
                    return Err(MacAudioCaptureError::PermissionMonitor(error.to_string()));
                }
            }
        }

        Ok(capture)
    }

    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub fn try_next_block(&mut self) -> Option<MacAudioBlock> {
        if !self.capture_enabled.load(Ordering::Acquire) {
            // Do not deliver blocks queued before revocation. Stop the native
            // unit on this consumer/control thread, then recycle queued blocks.
            let _ = self.stop();
            while self.ready.pop().is_some() {}
            return None;
        }
        self.ready.pop()
    }

    /// Exercise the same fail-closed gate used by the TCC monitor from the
    /// external hardware integration tests. This API is absent from product
    /// builds because the feature is enabled only by the tests package.
    #[cfg(feature = "test-fault-injection")]
    pub fn revoke_microphone_permission_for_test(&self) {
        self.capture_enabled.store(false, Ordering::Release);
    }

    pub fn metrics(&self) -> MacAudioCaptureMetrics {
        let callback_duration = self.counters.callback_duration.snapshot();
        MacAudioCaptureMetrics {
            callback_duration_samples: callback_duration.samples,
            callback_duration_p50_ns: callback_duration.p50_ns,
            callback_duration_p95_ns: callback_duration.p95_ns,
            callback_duration_p99_ns: callback_duration.p99_ns,
            callback_duration_max_ns: callback_duration.maximum_ns,
            callbacks: self.counters.callbacks.load(Ordering::Relaxed),
            frames_rendered: self.counters.frames_rendered.load(Ordering::Relaxed),
            blocks_queued: self.counters.blocks_queued.load(Ordering::Relaxed),
            buffer_starvations: self.counters.buffer_starvations.load(Ordering::Relaxed),
            queue_overflows: self.counters.queue_overflows.load(Ordering::Relaxed),
            render_failures: self.counters.render_failures.load(Ordering::Relaxed),
            oversized_callbacks: self.counters.oversized_callbacks.load(Ordering::Relaxed),
            timestamp_fallbacks: self.counters.timestamp_fallbacks.load(Ordering::Relaxed),
            last_render_status: self.counters.last_render_status.load(Ordering::Relaxed),
            last_render_bus_number: self.counters.last_render_bus_number.load(Ordering::Relaxed)
                as u32,
            last_render_frame_count: self
                .counters
                .last_render_frame_count
                .load(Ordering::Relaxed) as u32,
            queued_blocks: self.ready.len(),
            available_buffers: self.pool.free.len(),
            buffer_capacity: self.config.queue_capacity,
            permission_revoked: !self.capture_enabled.load(Ordering::Acquire),
        }
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.unit.is_none()
    }

    pub fn stop(&mut self) -> Result<(), MacAudioCaptureError> {
        self.permission_monitor_stop.store(true, Ordering::Release);
        if let Some(monitor) = self.permission_monitor.take() {
            let _ = monitor.join();
        }
        let stop_result = if let Some(mut unit) = self.unit.take() {
            let result = unit
                .stop()
                .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()));
            // Dispose the Audio Unit while its callback refcon is still alive.
            drop(unit);
            result
        } else {
            Ok(())
        };
        self.callback_context.take();
        stop_result
    }
}

fn inject_startup_failure_after_initialize() -> bool {
    #[cfg(feature = "test-fault-injection")]
    {
        static INJECTED: AtomicBool = AtomicBool::new(false);
        return std::env::var_os("SUPERIORTEAMS_TEST_AUDIO_FAIL_AFTER_INITIALIZE").is_some()
            && !INJECTED.swap(true, Ordering::AcqRel);
    }
    #[cfg(not(feature = "test-fault-injection"))]
    {
        false
    }
}

impl Drop for MacAudioCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MacAudioCaptureError {
    MicrophonePermission(&'static str),
    MicrophonePermissionRequest(&'static str),
    NoDefaultInputDevice,
    AudioUnit(String),
    CoreAudio {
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
    BufferPoolInvariant,
    PermissionMonitor(String),
}

impl fmt::Display for MacAudioCaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MicrophonePermission(status) => write!(
                formatter,
                "microphone access is {status}; grant access to the standalone lab in macOS Privacy & Security, then retry"
            ),
            Self::MicrophonePermissionRequest(reason) => {
                write!(
                    formatter,
                    "could not request macOS microphone access: {reason}"
                )
            }
            Self::NoDefaultInputDevice => {
                formatter.write_str("CoreAudio has no default input device")
            }
            Self::AudioUnit(error) => write!(formatter, "CoreAudio Audio Unit failed: {error}"),
            Self::CoreAudio { operation, status } => {
                write!(
                    formatter,
                    "CoreAudio failed to {operation} (OSStatus {status})"
                )
            }
            Self::UnsupportedChannelCount(channels) => {
                write!(
                    formatter,
                    "CoreAudio input channel count {channels} is unsupported"
                )
            }
            Self::UnsupportedSampleRate(rate) => {
                write!(
                    formatter,
                    "CoreAudio input sample rate {rate} Hz is unsupported"
                )
            }
            Self::UnsupportedStreamFormat {
                sample_format,
                channels,
                non_interleaved,
            } => write!(
                formatter,
                "CoreAudio did not accept packed interleaved float32 input (format {sample_format:?}, channels {channels}, non-interleaved {non_interleaved})"
            ),
            Self::AudioContract(error) => write!(formatter, "invalid common audio format: {error}"),
            Self::BufferAllocation(error) => {
                write!(formatter, "could not allocate audio buffers: {error}")
            }
            Self::BufferSizeOverflow => formatter.write_str("audio buffer sample count overflowed"),
            Self::BufferPoolInvariant => {
                formatter.write_str("CoreAudio buffer pool initialization failed")
            }
            Self::PermissionMonitor(error) => {
                write!(
                    formatter,
                    "could not start microphone permission monitor: {error}"
                )
            }
        }
    }
}

impl std::error::Error for MacAudioCaptureError {}

unsafe extern "C-unwind" fn audio_input_callback(
    refcon: NonNull<c_void>,
    action_flags: NonNull<AudioUnitRenderActionFlags>,
    timestamp: NonNull<AudioTimeStamp>,
    bus_number: u32,
    frame_count: u32,
    _io_data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: AudioUnitSession owns this boxed context from callback
    // registration through Audio Unit disposal, and CoreAudio passes back the
    // same refcon for this callback.
    let context = unsafe { &*(refcon.as_ptr().cast::<CallbackContext>()) };
    let _callback_duration = context.counters.callback_duration.measure();
    context.counters.callbacks.fetch_add(1, Ordering::Relaxed);
    context
        .counters
        .last_render_bus_number
        .store(u64::from(bus_number), Ordering::Relaxed);
    context
        .counters
        .last_render_frame_count
        .store(u64::from(frame_count), Ordering::Relaxed);

    // TCC is polled by a non-realtime monitor thread. This atomic gate keeps
    // AudioUnitRender from reading microphone data once revocation is observed
    // without calling Objective-C or blocking in the realtime callback.
    if !context.capture_enabled.load(Ordering::Acquire) {
        return NO_ERROR;
    }

    if frame_count > context.maximum_frames {
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        context
            .counters
            .last_render_status
            .store(kAudioUnitErr_TooManyFramesToProcess, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    }
    let Some(mut samples) = context.pool.free.pop() else {
        // Bounded backpressure: skip this realtime quantum and expose the loss
        // as a metric instead of blocking or allocating a replacement buffer.
        context
            .counters
            .buffer_starvations
            .fetch_add(1, Ordering::Relaxed);
        return NO_ERROR;
    };

    let Some(sample_count) = (frame_count as usize).checked_mul(context.channels as usize) else {
        context.pool.recycle(samples);
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    };
    if sample_count > samples.len() {
        context.pool.recycle(samples);
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    }
    let Some(buffer_bytes) = sample_count
        .checked_mul(mem::size_of::<f32>())
        .and_then(|bytes| u32::try_from(bytes).ok())
    else {
        context.pool.recycle(samples);
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    };
    let buffer = AudioBuffer {
        mNumberChannels: context.channels,
        mDataByteSize: buffer_bytes,
        mData: samples.as_mut_ptr().cast::<c_void>(),
    };
    let mut buffer_list = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [buffer],
    };
    // SAFETY: The HAL Output Audio Unit is initialized, its callback context
    // remains alive, and the preallocated interleaved float buffer covers the
    // requested frame count and channel count.
    let status = unsafe {
        AudioUnitRender(
            context.audio_unit,
            action_flags.as_ptr(),
            timestamp,
            bus_number,
            frame_count,
            NonNull::from(&mut buffer_list),
        )
    };
    if status != NO_ERROR {
        context
            .counters
            .render_failures
            .fetch_add(1, Ordering::Relaxed);
        context
            .counters
            .last_render_status
            .store(status, Ordering::Relaxed);
        context.pool.recycle(samples);
        return status;
    }
    context
        .counters
        .last_render_status
        .store(NO_ERROR, Ordering::Relaxed);

    // SAFETY: CoreAudio supplied a valid timestamp pointer for this callback.
    let timestamp = unsafe { timestamp.as_ref() };
    let host_time = if timestamp
        .mFlags
        .contains(AudioTimeStampFlags::HostTimeValid)
        && timestamp.mHostTime != 0
    {
        timestamp.mHostTime
    } else {
        context
            .counters
            .timestamp_fallbacks
            .fetch_add(1, Ordering::Relaxed);
        // SAFETY: This CoreAudio function reads the current host clock and has
        // no pointer or ownership preconditions.
        unsafe { AudioGetCurrentHostTime() }
    };
    // SAFETY: The host-time value came from CoreAudio's timestamp or host clock.
    let timestamp_ns = unsafe { AudioConvertHostTimeToNanos(host_time) };
    CaptureQueues {
        pool: &context.pool,
        ready: &context.ready,
        counters: &context.counters,
        audio_format: context.audio_format,
    }
    .enqueue(samples, sample_count, frame_count, timestamp_ns);
    NO_ERROR
}
