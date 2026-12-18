use std::{
    cell::UnsafeCell,
    collections::HashMap,
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::linux_model::{PipeWireAudioRecoveryAction, choose_pipewire_audio_recovery};
use crossbeam_queue::ArrayQueue;
use pipewire as pw;
use pw::{properties::properties, spa};
use superiorteams_media_core::audio::AudioFormat;

const PLAYBACK_QUEUE_CAPACITY: usize = 32;
const PLAYBACK_MAX_SAMPLES_PER_BLOCK: usize = 8192;
const MAX_PIPEWIRE_PLAYBACK_CHANNELS: u16 = 8;
const DEFAULT_PLAYBACK_SAMPLE_RATE_HZ: u32 = 48_000;
const DEFAULT_PLAYBACK_CHANNELS: u16 = 2;
const PLAYBACK_START_TIMEOUT: Duration = Duration::from_secs(5);
const PLAYBACK_RECOVERY_BACKOFF: Duration = Duration::from_secs(2);
const PLAYBACK_INACTIVE_RECOVERY_TIMEOUT: Duration = Duration::from_millis(250);
#[cfg(feature = "test-fault-injection")]
const PLAYBACK_TEST_INTERRUPT_AFTER_ACTIVE_ENV: &str =
    "SUPERIORTEAMS_PIPEWIRE_PLAYBACK_TEST_INTERRUPT_AFTER_ACTIVE";
#[cfg(feature = "test-fault-injection")]
const PLAYBACK_TEST_MIN_FRAMES_BEFORE_INTERRUPT: u64 = 48_000;

struct PlaybackTestFaultInjection {
    #[cfg(feature = "test-fault-injection")]
    interrupt_after_played_frames: bool,
    #[cfg(feature = "test-fault-injection")]
    injected: AtomicBool,
}

impl PlaybackTestFaultInjection {
    fn from_environment() -> Self {
        #[cfg(feature = "test-fault-injection")]
        {
            Self {
                interrupt_after_played_frames: std::env::var_os(
                    PLAYBACK_TEST_INTERRUPT_AFTER_ACTIVE_ENV,
                )
                .is_some_and(|value| value == "1"),
                injected: AtomicBool::new(false),
            }
        }
        #[cfg(not(feature = "test-fault-injection"))]
        {
            Self {}
        }
    }

    fn take_active_interruption(&self, frames_played: u64) -> bool {
        #[cfg(feature = "test-fault-injection")]
        {
            self.interrupt_after_played_frames
                // Let the selected sink monitor observe a real baseline tone
                // before tearing down the stream under test.
                && frames_played >= PLAYBACK_TEST_MIN_FRAMES_BEFORE_INTERRUPT
                && !self.injected.swap(true, Ordering::AcqRel)
        }
        #[cfg(not(feature = "test-fault-injection"))]
        {
            let _ = frames_played;
            false
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxPipeWireAudioPlaybackConfig {
    target_object: Option<String>,
    format: AudioFormat,
    target_latency_frames: Option<u32>,
}

impl LinuxPipeWireAudioPlaybackConfig {
    pub fn new(
        target_object: Option<String>,
        format: AudioFormat,
    ) -> Result<Self, LinuxPipeWireAudioPlaybackConfigError> {
        if target_object
            .as_deref()
            .is_some_and(|target| target.trim().is_empty())
        {
            return Err(LinuxPipeWireAudioPlaybackConfigError::EmptyTarget);
        }
        if format.channels() > MAX_PIPEWIRE_PLAYBACK_CHANNELS {
            return Err(
                LinuxPipeWireAudioPlaybackConfigError::UnsupportedChannelCount {
                    requested: format.channels(),
                    maximum: MAX_PIPEWIRE_PLAYBACK_CHANNELS,
                },
            );
        }
        Ok(Self {
            target_object,
            format,
            target_latency_frames: None,
        })
    }

    /// Requests a bounded stream latency for a realtime use case. Generic
    /// playback keeps the existing PipeWire quantum unless this is selected.
    pub fn with_target_latency_ms(
        mut self,
        latency_ms: u16,
    ) -> Result<Self, LinuxPipeWireAudioPlaybackConfigError> {
        if latency_ms == 0 || latency_ms > 500 {
            return Err(LinuxPipeWireAudioPlaybackConfigError::InvalidLatency {
                requested_ms: latency_ms,
            });
        }
        let frames = u64::from(self.format.sample_rate_hz())
            .saturating_mul(u64::from(latency_ms))
            .div_ceil(1_000);
        self.target_latency_frames = Some(u32::try_from(frames).map_err(|_| {
            LinuxPipeWireAudioPlaybackConfigError::InvalidLatency {
                requested_ms: latency_ms,
            }
        })?);
        Ok(self)
    }

    pub fn target_object(&self) -> Option<&str> {
        self.target_object.as_deref()
    }

    pub const fn format(&self) -> AudioFormat {
        self.format
    }

    /// Maximum interleaved samples accepted by one bounded PipeWire block.
    pub const fn maximum_samples_per_block(&self) -> usize {
        PLAYBACK_MAX_SAMPLES_PER_BLOCK
    }

    /// Maximum number of producer blocks held across leases and both queues.
    pub const fn maximum_outstanding_blocks(&self) -> usize {
        PLAYBACK_QUEUE_CAPACITY
    }

    /// Interleaved F32 bytes per frame; this is the SPA chunk stride.
    pub fn bytes_per_frame(&self) -> usize {
        bytes_per_frame(self.format)
    }

    /// Convert an interleaved sample count to frames under this channel layout.
    pub fn validate_interleaved_sample_count(
        &self,
        sample_count: usize,
    ) -> Result<usize, PipeWireAudioPlaybackSubmitError> {
        let channels = usize::from(self.format.channels());
        if sample_count == 0 {
            return Err(PipeWireAudioPlaybackSubmitError::EmptyBlock);
        }
        if !sample_count.is_multiple_of(channels) {
            return Err(PipeWireAudioPlaybackSubmitError::IncompleteInterleavedFrame);
        }
        if sample_count > PLAYBACK_MAX_SAMPLES_PER_BLOCK {
            return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
        }
        Ok(sample_count / channels)
    }

    /// Convert frames to interleaved samples, enforcing the preallocated bound.
    pub fn sample_count_for_frames(
        &self,
        frames_per_channel: usize,
    ) -> Result<usize, PipeWireAudioPlaybackSubmitError> {
        sample_count_for_frames(
            frames_per_channel,
            self.format,
            PLAYBACK_MAX_SAMPLES_PER_BLOCK,
        )
    }

    pub fn maximum_frames_per_channel(&self) -> usize {
        PLAYBACK_MAX_SAMPLES_PER_BLOCK / usize::from(self.format.channels())
    }
}

impl Default for LinuxPipeWireAudioPlaybackConfig {
    fn default() -> Self {
        let format = AudioFormat::new(DEFAULT_PLAYBACK_SAMPLE_RATE_HZ, DEFAULT_PLAYBACK_CHANNELS)
            .expect("default PipeWire playback format is valid");
        Self {
            target_object: None,
            format,
            target_latency_frames: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxPipeWireAudioPlaybackConfigError {
    EmptyTarget,
    UnsupportedChannelCount { requested: u16, maximum: u16 },
    InvalidLatency { requested_ms: u16 },
}

impl std::fmt::Display for LinuxPipeWireAudioPlaybackConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyTarget => {
                formatter.write_str("PipeWire audio playback target must not be empty")
            }
            Self::UnsupportedChannelCount { requested, maximum } => write!(
                formatter,
                "PipeWire audio playback channel count {requested} exceeds the maximum of {maximum}"
            ),
            Self::InvalidLatency { requested_ms } => write!(
                formatter,
                "PipeWire audio playback latency must be between 1 and 500 ms, requested {requested_ms} ms"
            ),
        }
    }
}

impl std::error::Error for LinuxPipeWireAudioPlaybackConfigError {}

fn sample_count_for_frames(
    frames_per_channel: usize,
    format: AudioFormat,
    maximum_samples: usize,
) -> Result<usize, PipeWireAudioPlaybackSubmitError> {
    if frames_per_channel == 0 {
        return Err(PipeWireAudioPlaybackSubmitError::EmptyBlock);
    }
    let sample_count = frames_per_channel
        .checked_mul(usize::from(format.channels()))
        .ok_or(PipeWireAudioPlaybackSubmitError::BlockTooLarge)?;
    if sample_count > maximum_samples {
        return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
    }
    Ok(sample_count)
}

fn bytes_per_frame(format: AudioFormat) -> usize {
    format.channels() as usize * std::mem::size_of::<f32>()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LinuxPipeWireAudioPlaybackMetrics {
    pub stream_node_id: u32,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub callbacks: u64,
    pub frames_requested: u64,
    pub frames_submitted: u64,
    pub frames_played: u64,
    pub callback_silence_frames: u64,
    pub callback_underflows: u64,
    pub queue_overflows: u64,
    pub buffer_pool_starvations: u64,
    pub output_buffer_failures: u64,
    /// F32 bytes copied from producer-owned blocks into PipeWire output buffers.
    pub staging_copy_bytes: u64,
    /// F32 bytes copied by `try_submit_interleaved` into the producer pool.
    pub output_copy_bytes: u64,
    /// PipeWire output buffer slots whose native Arc references were created.
    pub native_buffer_slots_created: u64,
    /// PipeWire output buffer slots whose native Arc references were released.
    pub native_buffer_slots_released: u64,
    /// Bounded reconnects attempted after an active stream was interrupted.
    pub recovery_attempts: u64,
    /// Reconnect attempts that reached active playback with the requested format.
    pub recovery_successes: u64,
    /// Submitted frames dropped during recovery, terminal shutdown, or stop.
    pub discarded_frames: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireAudioPlaybackSubmitError {
    Stopped,
    EmptyBlock,
    ChannelCountMismatch,
    IncompleteInterleavedFrame,
    BlockTooLarge,
    BufferPoolEmpty,
    QueueFull,
}

impl std::fmt::Display for PipeWireAudioPlaybackSubmitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Stopped => "PipeWire audio playback is stopped",
            Self::EmptyBlock => "audio playback block must contain samples",
            Self::ChannelCountMismatch => {
                "audio playback channel count does not match the selected format"
            }
            Self::IncompleteInterleavedFrame => {
                "audio playback block has an incomplete interleaved frame"
            }
            Self::BlockTooLarge => "audio playback block exceeds the preallocated buffer size",
            Self::BufferPoolEmpty => "all PipeWire audio playback buffers are in use",
            Self::QueueFull => "PipeWire audio playback queue is full",
        })
    }
}

impl std::error::Error for PipeWireAudioPlaybackSubmitError {}

#[derive(Default)]
struct PlaybackStats {
    stream_node_id: AtomicU32,
    sample_rate_hz: AtomicU32,
    channels: AtomicU32,
    callbacks: AtomicU64,
    frames_requested: AtomicU64,
    frames_submitted: AtomicU64,
    frames_played: AtomicU64,
    callback_silence_frames: AtomicU64,
    callback_underflows: AtomicU64,
    queue_overflows: AtomicU64,
    buffer_pool_starvations: AtomicU64,
    output_buffer_failures: AtomicU64,
    staging_copy_bytes: AtomicU64,
    output_copy_bytes: AtomicU64,
    native_buffer_slots_created: AtomicU64,
    native_buffer_slots_released: AtomicU64,
    producer_active: AtomicBool,
    stream_state: AtomicU32,
    worker_failed: AtomicBool,
    format_confirmed: AtomicBool,
    stream_ever_active: AtomicBool,
    recovering: AtomicBool,
    recovery_attempts: AtomicU64,
    recovery_successes: AtomicU64,
    discarded_frames: AtomicU64,
    buffer_sample_capacity: AtomicUsize,
}

/// PipeWire-owned output buffer metadata. Producer leases never hold this slot.
struct PipeWirePlaybackBufferSlot {
    submitted_frames: AtomicUsize,
}

/// Producer-owned bounded PCM block. PipeWire callbacks return this slot only
/// after copying its samples into the current stream's output buffer.
struct PlaybackProducerBufferSlot {
    samples: UnsafeCell<Box<[f32]>>,
    leased: AtomicBool,
    submitted_frames: AtomicUsize,
}

// SAFETY: a producer mutates `samples` only while holding the unique lease;
// submission transfers the slot to the worker queue, and the callback returns
// it to the available queue only after it has finished reading the samples.
unsafe impl Send for PlaybackProducerBufferSlot {}
// SAFETY: shared ownership of a slot is synchronized by its atomic lease and
// its exclusive presence in one of the bounded producer queues.
unsafe impl Sync for PlaybackProducerBufferSlot {}

struct PendingPlaybackBlock {
    slot: Arc<PlaybackProducerBufferSlot>,
    frame_offset: usize,
}

struct PlaybackProducerBuffers {
    available: Arc<ArrayQueue<Arc<PlaybackProducerBufferSlot>>>,
    submitted: Arc<ArrayQueue<Arc<PlaybackProducerBufferSlot>>>,
    // Only callbacks on this playback worker's PipeWire mainloop access the
    // pending block; producer threads use the lock-free queues above.
    pending: UnsafeCell<Option<PendingPlaybackBlock>>,
}

// SAFETY: pending is confined to the worker's serialized PipeWire callbacks;
// concurrent producers only access the independent ArrayQueue fields.
unsafe impl Send for PlaybackProducerBuffers {}
unsafe impl Sync for PlaybackProducerBuffers {}

impl PlaybackProducerBuffers {
    fn new() -> Arc<Self> {
        let available = Arc::new(ArrayQueue::new(PLAYBACK_QUEUE_CAPACITY));
        for _ in 0..PLAYBACK_QUEUE_CAPACITY {
            let slot = Arc::new(PlaybackProducerBufferSlot {
                samples: UnsafeCell::new(
                    vec![0.0_f32; PLAYBACK_MAX_SAMPLES_PER_BLOCK].into_boxed_slice(),
                ),
                leased: AtomicBool::new(false),
                submitted_frames: AtomicUsize::new(0),
            });
            assert!(available.push(slot).is_ok());
        }
        Arc::new(Self {
            available,
            submitted: Arc::new(ArrayQueue::new(PLAYBACK_QUEUE_CAPACITY)),
            pending: UnsafeCell::new(None),
        })
    }

    fn take_pending(&self) -> Option<PendingPlaybackBlock> {
        // SAFETY: called only on the worker thread that serializes callbacks.
        unsafe { (&mut *self.pending.get()).take() }
    }

    fn take_next(&self) -> Option<PendingPlaybackBlock> {
        self.take_pending().or_else(|| {
            self.submitted.pop().map(|slot| PendingPlaybackBlock {
                slot,
                frame_offset: 0,
            })
        })
    }

    fn set_pending(&self, pending: PendingPlaybackBlock) {
        // SAFETY: called only on the worker thread that serializes callbacks.
        unsafe { *self.pending.get() = Some(pending) };
    }

    fn recycle_pending(&self, stats: &PlaybackStats) {
        let Some(pending) = self.take_pending() else {
            return;
        };
        let remaining_frames = pending
            .slot
            .submitted_frames
            .load(Ordering::Acquire)
            .saturating_sub(pending.frame_offset);
        stats
            .discarded_frames
            .fetch_add(remaining_frames as u64, Ordering::Relaxed);
        pending.slot.submitted_frames.store(0, Ordering::Relaxed);
        pending.slot.leased.store(false, Ordering::Release);
        if self.available.push(pending.slot).is_err() {
            stats.output_buffer_failures.fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct PlaybackStreamData {
    stats: Arc<PlaybackStats>,
    producer_buffers: Arc<PlaybackProducerBuffers>,
    // Raw Arc references installed in pw_buffer::user_data. PipeWire does not
    // guarantee remove_buffer callbacks when a stream or listener is destroyed,
    // so keep an independent list for deterministic listener teardown.
    buffer_slots: HashMap<usize, usize>,
    format: AudioFormat,
    channels: usize,
}

impl Drop for PlaybackStreamData {
    fn drop(&mut self) {
        for raw_slot in self.buffer_slots.drain().map(|(_, raw)| raw) {
            release_pipewire_playback_buffer_slot(raw_slot, &self.stats);
        }
    }
}

fn release_pipewire_playback_buffer_slot(raw_slot: usize, stats: &PlaybackStats) {
    if raw_slot == 0 {
        return;
    }
    // SAFETY: every nonzero entry was created by Arc::into_raw in add_buffer
    // and is removed exactly once by remove_buffer or PlaybackStreamData::drop.
    unsafe {
        let slot = raw_slot as *const PipeWirePlaybackBufferSlot;
        let unplayed_frames = (*slot).submitted_frames.swap(0, Ordering::AcqRel);
        stats
            .discarded_frames
            .fetch_add(unplayed_frames as u64, Ordering::Relaxed);
        drop(Arc::from_raw(slot));
    }
    stats
        .native_buffer_slots_released
        .fetch_add(1, Ordering::Relaxed);
}

/// PipeWire output with fixed-capacity sample buffers and a non-blocking
/// mainloop callback. The producer owns conversion/mixing before submission.
pub struct LinuxPipeWireAudioPlayback {
    producer_buffers: Arc<PlaybackProducerBuffers>,
    stats: Arc<PlaybackStats>,
    stop_requested: Arc<AtomicBool>,
    format: AudioFormat,
    worker: Option<JoinHandle<Result<(), String>>>,
    stopped: bool,
    _not_send: PhantomData<Rc<()>>,
}

/// Producer lease over a preallocated CPU block. The PipeWire callback performs
/// one bounded copy into the current mapped SPA output buffer after submission.
pub struct LinuxPipeWireAudioPlaybackBuffer<'a> {
    slot: Option<Arc<PlaybackProducerBufferSlot>>,
    producer_buffers: Arc<PlaybackProducerBuffers>,
    stats: Arc<PlaybackStats>,
    stopped: Arc<AtomicBool>,
    format: AudioFormat,
    sample_capacity: usize,
    _session: PhantomData<&'a LinuxPipeWireAudioPlayback>,
}

impl LinuxPipeWireAudioPlaybackBuffer<'_> {
    pub fn samples_mut(&mut self) -> &mut [f32] {
        let slot = self.slot.as_mut().expect("playback buffer lease is active");
        // SAFETY: `leased` grants this buffer the unique mutable access; the
        // worker cannot read the slot until submit transfers it to its queue.
        let samples = unsafe { &mut *slot.samples.get() };
        assert!(self.sample_capacity > 0 && self.sample_capacity <= samples.len());
        &mut samples[..self.sample_capacity]
    }

    pub fn maximum_frames_per_channel(&self) -> usize {
        self.sample_capacity / usize::from(self.format.channels())
    }

    pub fn maximum_frames_per_channel_from_format(format: AudioFormat) -> usize {
        PLAYBACK_MAX_SAMPLES_PER_BLOCK / usize::from(format.channels())
    }

    pub fn submit(
        mut self,
        frames_per_channel: usize,
    ) -> Result<(), PipeWireAudioPlaybackSubmitError> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        if self.stats.recovering.load(Ordering::Acquire)
            || self.stats.worker_failed.load(Ordering::Acquire)
        {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        if frames_per_channel == 0 {
            return Err(PipeWireAudioPlaybackSubmitError::EmptyBlock);
        }
        let Some(slot) = self.slot.as_ref() else {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        };
        // SAFETY: this slot is exclusively leased to this producer.
        let sample_count = sample_count_for_frames(
            frames_per_channel,
            self.format,
            self.sample_capacity.min(PLAYBACK_MAX_SAMPLES_PER_BLOCK),
        )?;
        let samples_len = unsafe { (&*slot.samples.get()).len() };
        if sample_count > samples_len {
            return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
        }
        let slot = self.slot.take().expect("playback buffer lease is active");
        slot.submitted_frames
            .store(frames_per_channel, Ordering::Release);
        slot.leased.store(false, Ordering::Release);
        match self.producer_buffers.submitted.push(Arc::clone(&slot)) {
            Ok(()) => {
                self.stats
                    .frames_submitted
                    .fetch_add(frames_per_channel as u64, Ordering::Relaxed);
                self.stats.producer_active.store(true, Ordering::Release);
                Ok(())
            }
            Err(_) => {
                self.stats.queue_overflows.fetch_add(1, Ordering::Relaxed);
                slot.submitted_frames.store(0, Ordering::Relaxed);
                if self.producer_buffers.available.push(slot).is_err() {
                    self.stats
                        .output_buffer_failures
                        .fetch_add(1, Ordering::Relaxed);
                }
                Err(PipeWireAudioPlaybackSubmitError::QueueFull)
            }
        }
    }
}

impl Drop for LinuxPipeWireAudioPlaybackBuffer<'_> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            slot.leased.store(false, Ordering::Release);
            if self.producer_buffers.available.push(slot).is_err() {
                self.stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl LinuxPipeWireAudioPlayback {
    /// Start a default 48 kHz stereo F32 PipeWire output. `target_object` may
    /// be a sink node id/name; `None` selects the default sink.
    pub fn start(target_object: Option<&str>) -> Result<Self, String> {
        let format = LinuxPipeWireAudioPlaybackConfig::default().format();
        let config =
            LinuxPipeWireAudioPlaybackConfig::new(target_object.map(str::to_owned), format)
                .map_err(|error| error.to_string())?;
        Self::start_with_config(config)
    }

    /// Start PipeWire playback with an explicit interleaved F32 format.
    pub fn start_with_format(
        target_object: Option<&str>,
        format: AudioFormat,
    ) -> Result<Self, String> {
        let config =
            LinuxPipeWireAudioPlaybackConfig::new(target_object.map(str::to_owned), format)
                .map_err(|error| error.to_string())?;
        Self::start_with_config(config)
    }

    /// Starts voice playout with a latency target tuned to the selected
    /// transport endpoint. Wired output requests 40 ms; Bluetooth requests
    /// 100 ms. Generic playback APIs retain their existing default latency.
    pub fn start_for_voice_call(
        target_object: Option<&str>,
        format: AudioFormat,
        bluetooth: bool,
    ) -> Result<Self, String> {
        let latency_ms = if bluetooth { 100 } else { 40 };
        let config =
            LinuxPipeWireAudioPlaybackConfig::new(target_object.map(str::to_owned), format)
                .and_then(|config| config.with_target_latency_ms(latency_ms))
                .map_err(|error| error.to_string())?;
        Self::start_with_config(config)
    }

    pub fn start_with_config(config: LinuxPipeWireAudioPlaybackConfig) -> Result<Self, String> {
        super::PIPEWIRE_INIT.call_once(pw::init);
        let format = config.format;
        let target_latency_frames = config.target_latency_frames.unwrap_or(1024);
        let producer_buffers = PlaybackProducerBuffers::new();
        let stats = Arc::new(PlaybackStats::default());
        stats
            .sample_rate_hz
            .store(format.sample_rate_hz(), Ordering::Relaxed);
        stats
            .channels
            .store(u32::from(format.channels()), Ordering::Relaxed);
        let stop_requested = Arc::new(AtomicBool::new(false));
        let fault_injection = PlaybackTestFaultInjection::from_environment();
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let target_object = config.target_object;
        let worker = {
            let producer_buffers = Arc::clone(&producer_buffers);
            let stats = Arc::clone(&stats);
            let stop_requested = Arc::clone(&stop_requested);
            thread::Builder::new()
                .name("superiorteams-pipewire-playback".into())
                .spawn(move || {
                    run_pipewire_playback_worker(
                        target_object.as_deref(),
                        format,
                        target_latency_frames,
                        producer_buffers,
                        stats,
                        stop_requested,
                        fault_injection,
                        ready_sender,
                    )
                })
                .map_err(|error| format!("could not start PipeWire playback worker: {error}"))?
        };
        match ready_receiver.recv_timeout(PLAYBACK_START_TIMEOUT + Duration::from_secs(1)) {
            Ok(Ok(stream_node_id)) => {
                stats
                    .stream_node_id
                    .store(stream_node_id, Ordering::Relaxed);
            }
            Ok(Err(error)) => {
                let _ = worker.join();
                return Err(error);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                stop_requested.store(true, Ordering::Release);
                let _ = worker.join();
                return Err("PipeWire playback startup timed out after 5 seconds".into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = worker.join();
                return Err("PipeWire playback worker exited before stream startup".into());
            }
        }
        Ok(Self {
            producer_buffers,
            stats,
            stop_requested,
            format,
            worker: Some(worker),
            stopped: false,
            _not_send: PhantomData,
        })
    }

    /// Copy one caller-owned block into a bounded producer slot. The PipeWire
    /// callback copies the submitted samples into its current output buffer.
    pub fn try_submit_interleaved(
        &self,
        samples: &[f32],
    ) -> Result<(), PipeWireAudioPlaybackSubmitError> {
        if self.stopped {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        let config = LinuxPipeWireAudioPlaybackConfig {
            target_object: None,
            format: self.format,
            target_latency_frames: None,
        };
        let frames = config.validate_interleaved_sample_count(samples.len())?;
        let mut buffer = self.try_acquire_buffer()?;
        let output = buffer.samples_mut();
        if samples.len() > output.len() {
            return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
        }
        output[..samples.len()].copy_from_slice(samples);
        self.stats
            .output_copy_bytes
            .fetch_add(std::mem::size_of_val(samples) as u64, Ordering::Relaxed);
        buffer.submit(frames)
    }

    pub fn metrics(&self) -> LinuxPipeWireAudioPlaybackMetrics {
        LinuxPipeWireAudioPlaybackMetrics {
            stream_node_id: self.stats.stream_node_id.load(Ordering::Relaxed),
            sample_rate_hz: self.stats.sample_rate_hz.load(Ordering::Relaxed),
            channels: u16::try_from(self.stats.channels.load(Ordering::Relaxed))
                .unwrap_or_default(),
            callbacks: self.stats.callbacks.load(Ordering::Relaxed),
            frames_requested: self.stats.frames_requested.load(Ordering::Relaxed),
            frames_submitted: self.stats.frames_submitted.load(Ordering::Relaxed),
            frames_played: self.stats.frames_played.load(Ordering::Relaxed),
            callback_silence_frames: self.stats.callback_silence_frames.load(Ordering::Relaxed),
            callback_underflows: self.stats.callback_underflows.load(Ordering::Relaxed),
            queue_overflows: self.stats.queue_overflows.load(Ordering::Relaxed),
            buffer_pool_starvations: self.stats.buffer_pool_starvations.load(Ordering::Relaxed),
            output_buffer_failures: self.stats.output_buffer_failures.load(Ordering::Relaxed),
            staging_copy_bytes: self.stats.staging_copy_bytes.load(Ordering::Relaxed),
            output_copy_bytes: self.stats.output_copy_bytes.load(Ordering::Relaxed),
            native_buffer_slots_created: self
                .stats
                .native_buffer_slots_created
                .load(Ordering::Relaxed),
            native_buffer_slots_released: self
                .stats
                .native_buffer_slots_released
                .load(Ordering::Relaxed),
            recovery_attempts: self.stats.recovery_attempts.load(Ordering::Relaxed),
            recovery_successes: self.stats.recovery_successes.load(Ordering::Relaxed),
            discarded_frames: self.stats.discarded_frames.load(Ordering::Relaxed),
        }
    }

    pub const fn format(&self) -> AudioFormat {
        self.format
    }

    /// Mark input complete; silence after queued samples drain is intentional.
    pub fn finish_input(&self) {
        self.stats.producer_active.store(false, Ordering::Release);
    }

    pub fn stop(&mut self) -> Result<(), String> {
        if self.stopped {
            return Ok(());
        }
        self.stop_requested.store(true, Ordering::Release);
        self.stopped = true;
        let worker_result = self
            .worker
            .take()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| "PipeWire playback worker panicked".to_owned())?
            })
            .unwrap_or(Ok(()));
        while self.producer_buffers.available.pop().is_some() {}
        while let Some(slot) = self.producer_buffers.submitted.pop() {
            self.stats.discarded_frames.fetch_add(
                slot.submitted_frames.swap(0, Ordering::AcqRel) as u64,
                Ordering::Relaxed,
            );
        }
        let frames_submitted = self.stats.frames_submitted.load(Ordering::Acquire);
        let frames_accounted = self
            .stats
            .frames_played
            .load(Ordering::Acquire)
            .saturating_add(self.stats.discarded_frames.load(Ordering::Acquire));
        let frames_not_reconciled = frames_submitted.saturating_sub(frames_accounted);
        if frames_not_reconciled > 0 {
            self.stats
                .discarded_frames
                .fetch_add(frames_not_reconciled, Ordering::Relaxed);
        }
        worker_result
    }

    /// Lease a reusable producer buffer. The caller writes samples directly
    /// into this storage and submits it without a second staging copy.
    pub fn try_acquire_buffer(
        &self,
    ) -> Result<LinuxPipeWireAudioPlaybackBuffer<'_>, PipeWireAudioPlaybackSubmitError> {
        if self.stopped
            || self.stats.worker_failed.load(Ordering::Acquire)
            || self.stats.recovering.load(Ordering::Acquire)
        {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        let sample_capacity = self
            .stats
            .buffer_sample_capacity
            .load(Ordering::Acquire)
            .min(PLAYBACK_MAX_SAMPLES_PER_BLOCK);
        if sample_capacity == 0 {
            self.stats
                .buffer_pool_starvations
                .fetch_add(1, Ordering::Relaxed);
            return Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty);
        }
        let Some(slot) = self.producer_buffers.available.pop() else {
            self.stats
                .buffer_pool_starvations
                .fetch_add(1, Ordering::Relaxed);
            return Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty);
        };
        if slot
            .leased
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            self.stats
                .output_buffer_failures
                .fetch_add(1, Ordering::Relaxed);
            return Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty);
        }
        Ok(LinuxPipeWireAudioPlaybackBuffer {
            slot: Some(slot),
            producer_buffers: Arc::clone(&self.producer_buffers),
            stats: Arc::clone(&self.stats),
            stopped: Arc::clone(&self.stop_requested),
            format: self.format,
            sample_capacity,
            _session: PhantomData,
        })
    }
}

impl Drop for LinuxPipeWireAudioPlayback {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn run_pipewire_playback_worker(
    target_object: Option<&str>,
    format: AudioFormat,
    target_latency_frames: u32,
    producer_buffers: Arc<PlaybackProducerBuffers>,
    stats: Arc<PlaybackStats>,
    stop_requested: Arc<AtomicBool>,
    fault_injection: PlaybackTestFaultInjection,
    ready_sender: mpsc::SyncSender<Result<u32, String>>,
) -> Result<(), String> {
    let mut ready_sender = Some(ready_sender);
    let mut recovery_attempts = 0_u8;
    loop {
        if stop_requested.load(Ordering::Acquire) {
            producer_buffers.recycle_pending(&stats);
            return Ok(());
        }
        let result = run_pipewire_playback_worker_once(
            target_object,
            format,
            target_latency_frames,
            Arc::clone(&producer_buffers),
            Arc::clone(&stats),
            Arc::clone(&stop_requested),
            &fault_injection,
            ready_sender.take(),
        );
        match result {
            Ok(()) => {
                stats.recovering.store(false, Ordering::Release);
                producer_buffers.recycle_pending(&stats);
                return Ok(());
            }
            Err(_) if stop_requested.load(Ordering::Acquire) => {
                stats.recovering.store(false, Ordering::Release);
                producer_buffers.recycle_pending(&stats);
                return Ok(());
            }
            Err(error) => match choose_pipewire_audio_recovery(
                stats.stream_ever_active.load(Ordering::Acquire),
                recovery_attempts,
            ) {
                PipeWireAudioRecoveryAction::Stop => {
                    stats.worker_failed.store(true, Ordering::Release);
                    stats.recovering.store(false, Ordering::Release);
                    producer_buffers.recycle_pending(&stats);
                    return Err(error);
                }
                PipeWireAudioRecoveryAction::ReconnectStream => {
                    recovery_attempts = recovery_attempts.saturating_add(1);
                    stats.recovery_attempts.fetch_add(1, Ordering::Relaxed);
                    stats.recovering.store(true, Ordering::Release);
                    stats.worker_failed.store(false, Ordering::Release);
                    stats.stream_state.store(0, Ordering::Release);
                    stats.format_confirmed.store(false, Ordering::Release);
                    stats.buffer_sample_capacity.store(0, Ordering::Release);
                    stats.stream_node_id.store(0, Ordering::Release);

                    let deadline = Instant::now() + PLAYBACK_RECOVERY_BACKOFF;
                    while Instant::now() < deadline {
                        if stop_requested.load(Ordering::Acquire) {
                            stats.recovering.store(false, Ordering::Release);
                            producer_buffers.recycle_pending(&stats);
                            return Ok(());
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            },
        }
    }
}

fn run_pipewire_playback_worker_once(
    target_object: Option<&str>,
    format: AudioFormat,
    target_latency_frames: u32,
    producer_buffers: Arc<PlaybackProducerBuffers>,
    stats: Arc<PlaybackStats>,
    stop_requested: Arc<AtomicBool>,
    fault_injection: &PlaybackTestFaultInjection,
    mut ready_sender: Option<mpsc::SyncSender<Result<u32, String>>>,
) -> Result<(), String> {
    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|error| format!("PipeWire main loop creation failed: {error}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|error| format!("PipeWire context creation failed: {error}"))?;
    let core = context
        .connect_rc(None)
        .map_err(|error| format!("PipeWire server connection failed: {error}"))?;
    let node_latency = format!("{target_latency_frames}/{}", format.sample_rate_hz());
    let stream_properties = match target_object {
        Some(target_object) => properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::STREAM_IS_LIVE => "true",
            *pw::keys::NODE_LATENCY => node_latency.as_str(),
            *pw::keys::TARGET_OBJECT => target_object,
        },
        None => properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::STREAM_IS_LIVE => "true",
            *pw::keys::NODE_LATENCY => node_latency.as_str(),
        },
    };
    let stream = pw::stream::StreamRc::new(
        core,
        "SuperiorTeams Native Media Engine audio playback",
        stream_properties,
    )
    .map_err(|error| format!("could not create PipeWire playback stream: {error}"))?;
    let user_data = PlaybackStreamData {
        stats: Arc::clone(&stats),
        producer_buffers: Arc::clone(&producer_buffers),
        buffer_slots: HashMap::new(),
        format,
        channels: usize::from(format.channels()),
    };
    let listener = stream
        .add_local_listener_with_user_data(user_data)
        .add_buffer(|_, user_data, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: PipeWire owns this output buffer until remove_buffer.
            unsafe {
                let slot = Arc::new(PipeWirePlaybackBufferSlot {
                    submitted_frames: AtomicUsize::new(0),
                });
                let raw_slot = Arc::into_raw(slot) as usize;
                (*buffer).user_data = raw_slot as *mut std::ffi::c_void;
                if let Some(previous) = user_data.buffer_slots.insert(buffer as usize, raw_slot) {
                    release_pipewire_playback_buffer_slot(previous, &user_data.stats);
                }
                user_data
                    .stats
                    .native_buffer_slots_created
                    .fetch_add(1, Ordering::Relaxed);

                let sample_capacity = (*buffer)
                    .buffer
                    .as_ref()
                    .filter(|spa_buffer| spa_buffer.n_datas > 0 && !spa_buffer.datas.is_null())
                    .and_then(|spa_buffer| spa_buffer.datas.as_ref())
                    .filter(|data| {
                        !data.data.is_null()
                            && !data.chunk.is_null()
                            && (data.data as usize).is_multiple_of(std::mem::align_of::<f32>())
                    })
                    .map(|data| data.maxsize as usize / std::mem::size_of::<f32>())
                    .unwrap_or_default()
                    .min(PLAYBACK_MAX_SAMPLES_PER_BLOCK);
                if sample_capacity >= user_data.channels {
                    user_data
                        .stats
                        .buffer_sample_capacity
                        .fetch_max(sample_capacity, Ordering::Release);
                }
            }
        })
        .remove_buffer(|_, user_data, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: add_buffer installs one persistent Arc pointer.
            unsafe {
                let raw_slot = user_data
                    .buffer_slots
                    .remove(&(buffer as usize))
                    .unwrap_or((*buffer).user_data as usize);
                (*buffer).user_data = std::ptr::null_mut();
                release_pipewire_playback_buffer_slot(raw_slot, &user_data.stats);
            }
        })
        .state_changed(|_, user_data, _, state| {
            let value = match state {
                pw::stream::StreamState::Unconnected => 0,
                pw::stream::StreamState::Connecting => 1,
                pw::stream::StreamState::Paused => 2,
                pw::stream::StreamState::Streaming => 3,
                pw::stream::StreamState::Error(_) => 4,
            };
            user_data.stats.stream_state.store(value, Ordering::Release);
            if value == 4 {
                user_data.stats.worker_failed.store(true, Ordering::Release);
            }
        })
        .param_changed(|_, user_data, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Some(param) = param else { return };
            let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param)
            else {
                return;
            };
            if media_type != spa::param::format::MediaType::Audio
                || media_subtype != spa::param::format::MediaSubtype::Raw
            {
                return;
            }
            let mut raw = spa::param::audio::AudioInfoRaw::new();
            if raw.parse(param).is_err()
                || raw.format() != spa::param::audio::AudioFormat::F32LE
                || raw.rate() != user_data.format.sample_rate_hz()
                || raw.channels() != u32::from(user_data.format.channels())
            {
                user_data.stats.worker_failed.store(true, Ordering::Release);
                return;
            }
            user_data
                .stats
                .sample_rate_hz
                .store(raw.rate(), Ordering::Relaxed);
            user_data
                .stats
                .channels
                .store(raw.channels(), Ordering::Relaxed);
            user_data.channels = usize::from(user_data.format.channels());
            user_data
                .stats
                .format_confirmed
                .store(true, Ordering::Release);
        })
        .process(|stream, user_data| {
            user_data.stats.callbacks.fetch_add(1, Ordering::Relaxed);
            // SAFETY: the raw pointer is returned to PipeWire below.
            let raw = unsafe { stream.dequeue_raw_buffer() };
            if raw.is_null() {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let spa_buffer = unsafe { (*raw).buffer.as_ref() };
            let Some(spa_buffer) =
                spa_buffer.filter(|buffer| buffer.n_datas > 0 && !buffer.datas.is_null())
            else {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                // SAFETY: raw was dequeued from this stream and remains live.
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            };
            let data = unsafe { &mut *spa_buffer.datas };
            let Some(chunk) = (unsafe { data.chunk.as_mut() }) else {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            };
            if data.data.is_null() || data.maxsize < 4 {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            }
            let slot_ptr = unsafe { (*raw).user_data as *const PipeWirePlaybackBufferSlot };
            if slot_ptr.is_null() {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            }
            // SAFETY: add_buffer installed a persistent Arc until remove_buffer.
            unsafe { Arc::increment_strong_count(slot_ptr) };
            let slot = unsafe { Arc::from_raw(slot_ptr) };
            let sample_capacity = (data.maxsize as usize / std::mem::size_of::<f32>())
                .min(PLAYBACK_MAX_SAMPLES_PER_BLOCK);
            if sample_capacity < user_data.channels
                || !(data.data as usize).is_multiple_of(std::mem::align_of::<f32>())
            {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            }
            let requested_frames = sample_capacity / user_data.channels;
            user_data
                .stats
                .frames_requested
                .fetch_add(requested_frames as u64, Ordering::Relaxed);
            let frames_played = slot.submitted_frames.swap(0, Ordering::AcqRel);
            if frames_played > 0 {
                user_data
                    .stats
                    .frames_played
                    .fetch_add(frames_played as u64, Ordering::Relaxed);
            }

            let Some(mut pending) = user_data.producer_buffers.take_next() else {
                // The first callback may recycle an output buffer that has
                // never carried samples yet. Count underflow only after the
                // stream has actually delivered audio and a live producer has
                // no block ready for this callback.
                if user_data.stats.producer_active.load(Ordering::Acquire)
                    && user_data.stats.frames_played.load(Ordering::Relaxed) > 0
                {
                    user_data
                        .stats
                        .callback_underflows
                        .fetch_add(1, Ordering::Relaxed);
                    user_data
                        .stats
                        .callback_silence_frames
                        .fetch_add(requested_frames as u64, Ordering::Relaxed);
                }
                write_silent_output(raw, data, chunk, user_data.format);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            };
            let total_frames = pending.slot.submitted_frames.load(Ordering::Acquire);
            let remaining_frames = total_frames.saturating_sub(pending.frame_offset);
            if remaining_frames == 0 {
                pending.slot.submitted_frames.store(0, Ordering::Relaxed);
                pending.slot.leased.store(false, Ordering::Release);
                if user_data
                    .producer_buffers
                    .available
                    .push(pending.slot)
                    .is_err()
                {
                    user_data
                        .stats
                        .output_buffer_failures
                        .fetch_add(1, Ordering::Relaxed);
                }
                write_silent_output(raw, data, chunk, user_data.format);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            };
            let copied_frames = remaining_frames.min(requested_frames);
            let sample_offset = pending.frame_offset * user_data.channels;
            let sample_count = copied_frames * user_data.channels;
            let byte_count = sample_count * std::mem::size_of::<f32>();
            // SAFETY: the slot left the submitted queue after the producer
            // relinquished its unique lease; only this callback reads it until
            // it is returned to the available queue.
            let source = unsafe { &*pending.slot.samples.get() };
            let Some(source_samples) = source.get(sample_offset..sample_offset + sample_count)
            else {
                user_data
                    .stats
                    .discarded_frames
                    .fetch_add(remaining_frames as u64, Ordering::Relaxed);
                pending.slot.submitted_frames.store(0, Ordering::Relaxed);
                pending.slot.leased.store(false, Ordering::Release);
                if user_data
                    .producer_buffers
                    .available
                    .push(pending.slot)
                    .is_err()
                {
                    user_data
                        .stats
                        .output_buffer_failures
                        .fetch_add(1, Ordering::Relaxed);
                }
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                write_silent_output(raw, data, chunk, user_data.format);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            };
            let destination =
                unsafe { std::slice::from_raw_parts_mut(data.data as *mut f32, sample_count) };
            destination.copy_from_slice(source_samples);
            chunk.offset = 0;
            chunk.stride = bytes_per_frame(user_data.format) as i32;
            chunk.size = byte_count as u32;
            unsafe { (*raw).size = copied_frames as u64 };
            slot.submitted_frames
                .store(copied_frames, Ordering::Release);
            user_data
                .stats
                .staging_copy_bytes
                .fetch_add(byte_count as u64, Ordering::Relaxed);

            pending.frame_offset += copied_frames;
            if pending.frame_offset < total_frames {
                user_data.producer_buffers.set_pending(pending);
            } else {
                pending.slot.submitted_frames.store(0, Ordering::Relaxed);
                pending.slot.leased.store(false, Ordering::Release);
                if user_data
                    .producer_buffers
                    .available
                    .push(pending.slot)
                    .is_err()
                {
                    user_data
                        .stats
                        .output_buffer_failures
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            unsafe { stream.queue_raw_buffer(raw) };
        })
        .register()
        .map_err(|error| format!("could not register PipeWire playback callbacks: {error}"))?;

    let mut raw = spa::param::audio::AudioInfoRaw::new();
    raw.set_format(spa::param::audio::AudioFormat::F32LE);
    raw.set_rate(format.sample_rate_hz());
    raw.set_channels(u32::from(format.channels()));
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    for (channel, value) in channel_positions(usize::from(format.channels()))
        .into_iter()
        .enumerate()
    {
        position[channel] = value;
    }
    raw.set_position(position);
    let format = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: raw.into(),
    };
    let format_bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(format),
    )
    .map_err(|error| format!("could not serialize PipeWire playback format: {error}"))?
    .0
    .into_inner();
    let format_pod = spa::pod::Pod::from_bytes(&format_bytes)
        .ok_or_else(|| "could not build PipeWire playback format parameter".to_owned())?;
    let mut params = [format_pod];
    // Keep playback callbacks on this mainloop so add/remove/process and
    // listener teardown are serialized. The callback does only bounded copies
    // into mapped output buffers; RT_PROCESS would require a separate quiescence
    // barrier before reclaiming per-buffer user_data during teardown.
    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|error| format!("could not connect PipeWire playback stream: {error}"))?;

    let mut notified = false;
    let mut inactive_since = None;
    let deadline = Instant::now() + PLAYBACK_START_TIMEOUT;
    while !stop_requested.load(Ordering::Acquire) {
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)))
            < 0
        {
            stats.worker_failed.store(true, Ordering::Release);
            break;
        }
        let state = stats.stream_state.load(Ordering::Acquire);
        if state == 4 || stats.worker_failed.load(Ordering::Acquire) {
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Err("PipeWire playback stream negotiation failed".into()));
            }
            stats.worker_failed.store(true, Ordering::Release);
            break;
        }
        if notified {
            let producer_active = stats.producer_active.load(Ordering::Acquire);
            let interrupted = state == 0 || state == 1 || (state == 2 && producer_active);
            if state == 3 {
                inactive_since = None;
            } else if interrupted {
                let since = inactive_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= PLAYBACK_INACTIVE_RECOVERY_TIMEOUT {
                    stats.worker_failed.store(true, Ordering::Release);
                    break;
                }
            } else {
                inactive_since = None;
            }
        }
        if state == 3 && !notified && stats.format_confirmed.load(Ordering::Acquire) {
            let stream_node_id = stream.node_id();
            if stream_node_id == u32::MAX {
                if let Some(sender) = ready_sender.take() {
                    let _ = sender.send(Err(
                        "PipeWire playback became active without a node id".into()
                    ));
                }
                stats.worker_failed.store(true, Ordering::Release);
                break;
            }
            if stats.buffer_sample_capacity.load(Ordering::Acquire) == 0 {
                if let Some(sender) = ready_sender.take() {
                    let _ = sender.send(Err(
                        "PipeWire playback stream has no usable output buffers".into(),
                    ));
                }
                stats.worker_failed.store(true, Ordering::Release);
                break;
            }
            stats
                .stream_node_id
                .store(stream_node_id, Ordering::Relaxed);
            stats.stream_ever_active.store(true, Ordering::Release);
            if stats.recovering.swap(false, Ordering::AcqRel) {
                stats.recovery_successes.fetch_add(1, Ordering::Relaxed);
            }
            stats.worker_failed.store(false, Ordering::Release);
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Ok(stream_node_id));
            }
            notified = true;
        }
        if !notified && Instant::now() >= deadline {
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Err(
                    "PipeWire playback stream did not become active in 5 seconds".into(),
                ));
            }
            stats.worker_failed.store(true, Ordering::Release);
            break;
        }
        if notified
            && fault_injection.take_active_interruption(stats.frames_played.load(Ordering::Acquire))
        {
            stats.worker_failed.store(true, Ordering::Release);
            break;
        }
    }
    drop(listener);
    drop(stream);
    if stats.worker_failed.load(Ordering::Acquire) {
        Err("PipeWire playback stream failed".into())
    } else {
        Ok(())
    }
}

fn write_silent_output(
    raw: *mut pw::sys::pw_buffer,
    data: &mut spa::sys::spa_data,
    chunk: &mut spa::sys::spa_chunk,
    format: AudioFormat,
) {
    let stride = bytes_per_frame(format);
    let size = bounded_silent_output_size(data.maxsize as usize, stride);
    let output = unsafe { std::slice::from_raw_parts_mut(data.data as *mut u8, size) };
    output.fill(0);
    chunk.offset = 0;
    chunk.stride = stride as i32;
    chunk.size = size as u32;
    unsafe { (*raw).size = (size / stride) as u64 };
}

fn bounded_silent_output_size(max_size: usize, stride: usize) -> usize {
    let size = max_size.min(PLAYBACK_MAX_SAMPLES_PER_BLOCK * std::mem::size_of::<f32>());
    size - size % stride
}

fn channel_positions(channels: usize) -> [u32; spa::param::audio::MAX_CHANNELS] {
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    let layout: &[u32] = match channels {
        1 => &[spa::sys::SPA_AUDIO_CHANNEL_MONO],
        2 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
        ],
        3 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
            spa::sys::SPA_AUDIO_CHANNEL_FC,
        ],
        4 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
            spa::sys::SPA_AUDIO_CHANNEL_RL,
            spa::sys::SPA_AUDIO_CHANNEL_RR,
        ],
        5 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
            spa::sys::SPA_AUDIO_CHANNEL_FC,
            spa::sys::SPA_AUDIO_CHANNEL_RL,
            spa::sys::SPA_AUDIO_CHANNEL_RR,
        ],
        6 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
            spa::sys::SPA_AUDIO_CHANNEL_FC,
            spa::sys::SPA_AUDIO_CHANNEL_LFE,
            spa::sys::SPA_AUDIO_CHANNEL_SL,
            spa::sys::SPA_AUDIO_CHANNEL_SR,
        ],
        7 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
            spa::sys::SPA_AUDIO_CHANNEL_FC,
            spa::sys::SPA_AUDIO_CHANNEL_LFE,
            spa::sys::SPA_AUDIO_CHANNEL_RL,
            spa::sys::SPA_AUDIO_CHANNEL_RR,
            spa::sys::SPA_AUDIO_CHANNEL_RC,
        ],
        8 => &[
            spa::sys::SPA_AUDIO_CHANNEL_FL,
            spa::sys::SPA_AUDIO_CHANNEL_FR,
            spa::sys::SPA_AUDIO_CHANNEL_FC,
            spa::sys::SPA_AUDIO_CHANNEL_LFE,
            spa::sys::SPA_AUDIO_CHANNEL_RL,
            spa::sys::SPA_AUDIO_CHANNEL_RR,
            spa::sys::SPA_AUDIO_CHANNEL_SL,
            spa::sys::SPA_AUDIO_CHANNEL_SR,
        ],
        _ => &[],
    };
    if layout.len() == channels {
        position[..channels].copy_from_slice(layout);
    }
    position
}

/// Produce a diagnostic 440 Hz stereo tone using the bounded PipeWire output.
/// Existing PipeWire diagnostic configuration. Native playback owns the
/// pool capacities and its negotiated stream contract.
pub(crate) fn tone_profile() -> superiorteams_media_application::ports::audio::TonePlaybackProfile {
    superiorteams_media_application::ports::audio::TonePlaybackProfile {
        backend_label: "PipeWire",
        sample_rate_hz: DEFAULT_PLAYBACK_SAMPLE_RATE_HZ,
        channels: DEFAULT_PLAYBACK_CHANNELS,
        frames_per_block: 1200,
        // Leave producer slots free after priming so the pacing loop can
        // replace queued blocks before the output callback drains the pool.
        priming_blocks: PLAYBACK_QUEUE_CAPACITY.saturating_sub(8),
        block_period: Duration::from_millis(25),
        amplitude: 0.12,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_silence_is_bounded_and_aligned_to_complete_frames() {
        let stereo = AudioFormat::new(48_000, 2).unwrap();
        let six_channel = AudioFormat::new(48_000, 6).unwrap();

        assert_eq!(
            bounded_silent_output_size(usize::MAX, bytes_per_frame(stereo)),
            32_768
        );
        assert_eq!(
            bounded_silent_output_size(usize::MAX, bytes_per_frame(six_channel)),
            32_760
        );
        assert_eq!(
            bounded_silent_output_size(1_000, bytes_per_frame(stereo)),
            1_000
        );
    }

    #[test]
    fn playback_listener_teardown_releases_remaining_pipewire_buffer_slots() {
        let stats = Arc::new(PlaybackStats::default());
        let slot = Arc::new(PipeWirePlaybackBufferSlot {
            submitted_frames: AtomicUsize::new(24),
        });
        let slot_weak = Arc::downgrade(&slot);
        let raw_slot = Arc::into_raw(slot) as usize;
        let mut buffer_slots = HashMap::new();
        buffer_slots.insert(1, raw_slot);
        stats
            .native_buffer_slots_created
            .store(1, Ordering::Relaxed);

        let listener_data = PlaybackStreamData {
            stats: Arc::clone(&stats),
            producer_buffers: PlaybackProducerBuffers::new(),
            buffer_slots,
            format: AudioFormat::new(48_000, 2).unwrap(),
            channels: 2,
        };
        drop(listener_data);

        assert!(slot_weak.upgrade().is_none());
        assert_eq!(stats.native_buffer_slots_created.load(Ordering::Relaxed), 1);
        assert_eq!(
            stats.native_buffer_slots_released.load(Ordering::Relaxed),
            1
        );
        assert_eq!(stats.discarded_frames.load(Ordering::Relaxed), 24);
    }
}
