use std::{
    cell::UnsafeCell,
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

use crossbeam_queue::ArrayQueue;
use pipewire as pw;
use pw::{properties::properties, spa};

const PLAYBACK_QUEUE_CAPACITY: usize = 32;
const PLAYBACK_MAX_SAMPLES_PER_BLOCK: usize = 8192;
const PLAYBACK_SAMPLE_RATE_HZ: u32 = 48_000;
const PLAYBACK_CHANNELS: u16 = 2;
const PLAYBACK_START_TIMEOUT: Duration = Duration::from_secs(5);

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
    pub staging_copy_bytes: u64,
    pub output_copy_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireAudioPlaybackSubmitError {
    Stopped,
    EmptyBlock,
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
    producer_active: AtomicBool,
    stream_state: AtomicU32,
    worker_failed: AtomicBool,
}

#[derive(Clone, Copy, Default)]
struct PlaybackBufferView {
    buffer: usize,
    samples: usize,
    sample_capacity: usize,
    chunk: usize,
}

struct PipeWirePlaybackBufferSlot {
    view: UnsafeCell<PlaybackBufferView>,
    leased: AtomicBool,
    submitted_frames: AtomicUsize,
}

// SAFETY: PipeWire exposes each dequeued buffer to one producer lease at a
// time; the worker only updates the view after PipeWire returns that buffer.
unsafe impl Send for PipeWirePlaybackBufferSlot {}
// SAFETY: shared references only inspect immutable metadata. The sample slice
// is mutable only through the unique playback lease tracked by `leased`.
unsafe impl Sync for PipeWirePlaybackBufferSlot {}

struct PlaybackStreamData {
    stats: Arc<PlaybackStats>,
    available_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    channels: usize,
}

/// PipeWire output with fixed-capacity sample buffers and a non-blocking
/// realtime callback. The producer owns conversion/mixing before submission.
pub struct LinuxPipeWireAudioPlayback {
    available_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    submitted_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    stats: Arc<PlaybackStats>,
    stop_requested: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
    stopped: bool,
    _not_send: PhantomData<Rc<()>>,
}

/// Producer lease over a dequeued PipeWire output buffer. Samples are written
/// directly into the mapped SPA storage and submitted without payload copies.
pub struct LinuxPipeWireAudioPlaybackBuffer<'a> {
    slot: Option<Arc<PipeWirePlaybackBufferSlot>>,
    available_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    submitted_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    stats: Arc<PlaybackStats>,
    stopped: Arc<AtomicBool>,
    _session: PhantomData<&'a LinuxPipeWireAudioPlayback>,
}

impl LinuxPipeWireAudioPlaybackBuffer<'_> {
    pub fn samples_mut(&mut self) -> &mut [f32] {
        let slot = self.slot.as_mut().expect("playback buffer lease is active");
        // SAFETY: the unique lease sets `slot.leased`; PipeWire does not own
        // this buffer until submit returns it to the worker queue.
        let view = unsafe { *slot.view.get() };
        assert!(view.samples != 0 && view.sample_capacity > 0);
        assert_eq!(view.samples % std::mem::align_of::<f32>(), 0);
        unsafe { std::slice::from_raw_parts_mut(view.samples as *mut f32, view.sample_capacity) }
    }

    pub fn maximum_frames_per_channel(&self) -> usize {
        self.slot
            .as_ref()
            .map(|slot| unsafe { (*slot.view.get()).sample_capacity })
            .unwrap_or_default()
            / usize::from(PLAYBACK_CHANNELS)
    }

    pub const fn maximum_frames_per_channel_from_format() -> usize {
        PLAYBACK_MAX_SAMPLES_PER_BLOCK / PLAYBACK_CHANNELS as usize
    }

    pub fn submit(
        mut self,
        frames_per_channel: usize,
    ) -> Result<(), PipeWireAudioPlaybackSubmitError> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        if frames_per_channel == 0 {
            return Err(PipeWireAudioPlaybackSubmitError::EmptyBlock);
        }
        let sample_count = frames_per_channel
            .checked_mul(usize::from(PLAYBACK_CHANNELS))
            .ok_or(PipeWireAudioPlaybackSubmitError::BlockTooLarge)?;
        let Some(slot) = self.slot.as_ref() else {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        };
        // SAFETY: this slot is exclusively leased to this producer.
        let view = unsafe { *slot.view.get() };
        if sample_count > view.sample_capacity || sample_count > PLAYBACK_MAX_SAMPLES_PER_BLOCK {
            return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
        }
        let byte_size = sample_count
            .checked_mul(std::mem::size_of::<f32>())
            .and_then(|bytes| u32::try_from(bytes).ok())
            .ok_or(PipeWireAudioPlaybackSubmitError::BlockTooLarge)?;
        // SAFETY: the slot remains dequeued and owned by this lease until it
        // enters the submitted queue below.
        unsafe {
            let buffer = &mut *(view.buffer as *mut pw::sys::pw_buffer);
            let chunk = &mut *(view.chunk as *mut spa::sys::spa_chunk);
            buffer.size = frames_per_channel as u64;
            chunk.offset = 0;
            chunk.size = byte_size;
            chunk.stride = (usize::from(PLAYBACK_CHANNELS) * 4) as i32;
        }
        let slot = self.slot.take().expect("playback buffer lease is active");
        slot.submitted_frames
            .store(frames_per_channel, Ordering::Release);
        slot.leased.store(false, Ordering::Release);
        match self.submitted_buffers.push(Arc::clone(&slot)) {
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
                if self.available_buffers.push(slot).is_err() {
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
            if self.available_buffers.push(slot).is_err() {
                self.stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl LinuxPipeWireAudioPlayback {
    /// Start a 48 kHz stereo F32 PipeWire output. `target_object` may be a sink
    /// node id/name; `None` lets the session manager select the default sink.
    pub fn start(target_object: Option<&str>) -> Result<Self, String> {
        if target_object.is_some_and(|target| target.trim().is_empty()) {
            return Err("PipeWire audio playback target must not be empty".into());
        }
        super::PIPEWIRE_INIT.call_once(pw::init);
        let available_buffers = Arc::new(ArrayQueue::new(PLAYBACK_QUEUE_CAPACITY));
        let submitted_buffers = Arc::new(ArrayQueue::new(PLAYBACK_QUEUE_CAPACITY));
        let stats = Arc::new(PlaybackStats::default());
        let stop_requested = Arc::new(AtomicBool::new(false));
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let target_object = target_object.map(str::to_owned);
        let worker = {
            let available_buffers = Arc::clone(&available_buffers);
            let submitted_buffers = Arc::clone(&submitted_buffers);
            let stats = Arc::clone(&stats);
            let stop_requested = Arc::clone(&stop_requested);
            thread::Builder::new()
                .name("superiorteams-pipewire-playback".into())
                .spawn(move || {
                    run_pipewire_playback_worker(
                        target_object.as_deref(),
                        available_buffers,
                        submitted_buffers,
                        stats,
                        stop_requested,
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
            available_buffers,
            submitted_buffers,
            stats,
            stop_requested,
            worker: Some(worker),
            stopped: false,
            _not_send: PhantomData,
        })
    }

    /// Copy one caller-owned block directly into a dequeued PipeWire buffer.
    pub fn try_submit_interleaved(
        &self,
        samples: &[f32],
    ) -> Result<(), PipeWireAudioPlaybackSubmitError> {
        if self.stopped {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        if samples.is_empty() {
            return Err(PipeWireAudioPlaybackSubmitError::EmptyBlock);
        }
        if !samples.len().is_multiple_of(usize::from(PLAYBACK_CHANNELS)) {
            return Err(PipeWireAudioPlaybackSubmitError::IncompleteInterleavedFrame);
        }
        if samples.len() > PLAYBACK_MAX_SAMPLES_PER_BLOCK {
            return Err(PipeWireAudioPlaybackSubmitError::BlockTooLarge);
        }
        let frames = samples.len() / usize::from(PLAYBACK_CHANNELS);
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
        }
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
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "PipeWire playback worker panicked".to_owned())??;
        }
        while self.available_buffers.pop().is_some() {}
        while self.submitted_buffers.pop().is_some() {}
        Ok(())
    }

    /// Lease a reusable producer buffer. The caller writes samples directly
    /// into this storage and submits it without a second staging copy.
    pub fn try_acquire_buffer(
        &self,
    ) -> Result<LinuxPipeWireAudioPlaybackBuffer<'_>, PipeWireAudioPlaybackSubmitError> {
        if self.stopped || self.stats.worker_failed.load(Ordering::Acquire) {
            return Err(PipeWireAudioPlaybackSubmitError::Stopped);
        }
        let Some(slot) = self.available_buffers.pop() else {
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
            available_buffers: Arc::clone(&self.available_buffers),
            submitted_buffers: Arc::clone(&self.submitted_buffers),
            stats: Arc::clone(&self.stats),
            stopped: Arc::clone(&self.stop_requested),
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
    available_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    submitted_buffers: Arc<ArrayQueue<Arc<PipeWirePlaybackBufferSlot>>>,
    stats: Arc<PlaybackStats>,
    stop_requested: Arc<AtomicBool>,
    ready_sender: mpsc::SyncSender<Result<u32, String>>,
) -> Result<(), String> {
    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|error| format!("PipeWire main loop creation failed: {error}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|error| format!("PipeWire context creation failed: {error}"))?;
    let core = context
        .connect_rc(None)
        .map_err(|error| format!("PipeWire server connection failed: {error}"))?;
    let stream_properties = match target_object {
        Some(target_object) => properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::STREAM_IS_LIVE => "true",
            *pw::keys::NODE_LATENCY => "1024/48000",
            *pw::keys::TARGET_OBJECT => target_object,
        },
        None => properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::STREAM_IS_LIVE => "true",
            *pw::keys::NODE_LATENCY => "1024/48000",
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
        available_buffers: Arc::clone(&available_buffers),
        channels: usize::from(PLAYBACK_CHANNELS),
    };
    let listener = stream
        .add_local_listener_with_user_data(user_data)
        .add_buffer(|_, _, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: PipeWire owns this output buffer until remove_buffer.
            unsafe {
                let slot = Arc::new(PipeWirePlaybackBufferSlot {
                    view: UnsafeCell::new(PlaybackBufferView {
                        buffer: buffer as usize,
                        ..PlaybackBufferView::default()
                    }),
                    leased: AtomicBool::new(false),
                    submitted_frames: AtomicUsize::new(0),
                });
                (*buffer).user_data = Arc::into_raw(slot) as *mut std::ffi::c_void;
            }
        })
        .remove_buffer(|_, _, buffer| {
            if buffer.is_null() {
                return;
            }
            // SAFETY: add_buffer installs one persistent Arc pointer.
            unsafe {
                let raw = (*buffer).user_data as *const PipeWirePlaybackBufferSlot;
                if !raw.is_null() {
                    (*buffer).user_data = std::ptr::null_mut();
                    drop(Arc::from_raw(raw));
                }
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
                || raw.rate() != PLAYBACK_SAMPLE_RATE_HZ
                || raw.channels() != u32::from(PLAYBACK_CHANNELS)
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
            user_data.channels = usize::from(PLAYBACK_CHANNELS);
        })
        .process(|stream, user_data| {
            user_data.stats.callbacks.fetch_add(1, Ordering::Relaxed);
            // SAFETY: the raw pointer is returned to PipeWire below unless
            // ownership is transferred to the producer's available queue.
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
            if slot.leased.load(Ordering::Acquire)
                || sample_capacity < user_data.channels
                || !(data.data as usize).is_multiple_of(std::mem::align_of::<f32>())
            {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                unsafe { stream.queue_raw_buffer(raw) };
                return;
            }
            unsafe {
                *slot.view.get() = PlaybackBufferView {
                    buffer: raw as usize,
                    samples: data.data as usize,
                    sample_capacity,
                    chunk: chunk as *mut spa::sys::spa_chunk as usize,
                }
            };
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
            } else if user_data.stats.producer_active.load(Ordering::Acquire) {
                user_data
                    .stats
                    .callback_underflows
                    .fetch_add(1, Ordering::Relaxed);
                user_data
                    .stats
                    .callback_silence_frames
                    .fetch_add(requested_frames as u64, Ordering::Relaxed);
            }
            if user_data.available_buffers.push(Arc::clone(&slot)).is_err() {
                // If the producer has not consumed an available slot, emit a
                // bounded silent buffer instead of retaining PipeWire memory.
                let output = unsafe {
                    std::slice::from_raw_parts_mut(data.data as *mut u8, data.maxsize as usize)
                };
                output.fill(0);
                chunk.offset = 0;
                chunk.stride = (user_data.channels * 4) as i32;
                chunk.size = data.maxsize;
                user_data
                    .stats
                    .callback_silence_frames
                    .fetch_add(requested_frames as u64, Ordering::Relaxed);
                unsafe { stream.queue_raw_buffer(raw) };
            }
        })
        .register()
        .map_err(|error| format!("could not register PipeWire playback callbacks: {error}"))?;

    let mut raw = spa::param::audio::AudioInfoRaw::new();
    raw.set_format(spa::param::audio::AudioFormat::F32LE);
    raw.set_rate(PLAYBACK_SAMPLE_RATE_HZ);
    raw.set_channels(u32::from(PLAYBACK_CHANNELS));
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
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
    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::AUTOCONNECT
                | pw::stream::StreamFlags::MAP_BUFFERS
                | pw::stream::StreamFlags::RT_PROCESS,
            &mut params,
        )
        .map_err(|error| format!("could not connect PipeWire playback stream: {error}"))?;

    let mut ready_sender = Some(ready_sender);
    let mut notified = false;
    let deadline = Instant::now() + PLAYBACK_START_TIMEOUT;
    while !stop_requested.load(Ordering::Acquire) {
        while let Some(slot) = submitted_buffers.pop() {
            let view = unsafe { *slot.view.get() };
            if view.buffer == 0 {
                stats.output_buffer_failures.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            // Only the PipeWire loop thread may queue a raw stream buffer.
            unsafe {
                stream.queue_raw_buffer(view.buffer as *mut pw::sys::pw_buffer);
            }
        }
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)))
            < 0
        {
            stats.worker_failed.store(true, Ordering::Release);
            break;
        }
        let state = stats.stream_state.load(Ordering::Acquire);
        if state == 3 && !notified {
            let stream_node_id = stream.node_id();
            if stream_node_id == u32::MAX {
                let _ = ready_sender.take().expect("startup response").send(Err(
                    "PipeWire playback became active without a node id".into(),
                ));
                break;
            }
            let _ = ready_sender
                .take()
                .expect("startup response")
                .send(Ok(stream_node_id));
            notified = true;
        }
        if state == 4 || stats.worker_failed.load(Ordering::Acquire) {
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Err("PipeWire playback stream negotiation failed".into()));
            }
            stats.worker_failed.store(true, Ordering::Release);
            break;
        }
        if !notified && Instant::now() >= deadline {
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Err(
                    "PipeWire playback stream did not become active in 5 seconds".into(),
                ));
            }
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

/// Produce a diagnostic 440 Hz stereo tone using the bounded PipeWire output.
/// Existing PipeWire diagnostic configuration. Native playback owns the
/// pool capacities and its negotiated stream contract.
pub(crate) fn tone_profile() -> superiorteams_media_application::ports::audio::TonePlaybackProfile {
    superiorteams_media_application::ports::audio::TonePlaybackProfile {
        backend_label: "PipeWire",
        sample_rate_hz: PLAYBACK_SAMPLE_RATE_HZ,
        channels: PLAYBACK_CHANNELS,
        frames_per_block: 1200,
        priming_blocks: PLAYBACK_QUEUE_CAPACITY,
        block_period: Duration::from_millis(25),
        amplitude: 0.12,
    }
}
