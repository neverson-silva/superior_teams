use std::{
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle, Thread},
    time::{Duration, Instant},
};

use crate::linux_model::{PipeWireAudioRecoveryAction, choose_pipewire_audio_recovery};
use crossbeam_queue::ArrayQueue;
use pipewire as pw;
use pw::{properties::properties, spa};
use superiorteams_media_core::audio::{AudioBlock, AudioBlockQueue, AudioFormat};

const AUDIO_QUEUE_CAPACITY: usize = 16;
const AUDIO_MAX_SAMPLES_PER_BLOCK: usize = 16_384;
const PIPEWIRE_STREAM_START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LinuxPipeWireAudioMetrics {
    pub stream_node_id: u32,
    pub captures_sink_monitor: bool,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub callbacks: u64,
    pub blocks_received: u64,
    pub frames_per_channel: u64,
    pub peak_absolute_sample: u32,
    pub queue_overflows: u64,
    pub buffer_pool_starvations: u64,
    pub malformed_buffers: u64,
    pub timestamp_metadata_buffers: u64,
    pub timestamp_fallbacks: u64,
    pub recovery_attempts: u64,
}

impl LinuxPipeWireAudioMetrics {
    pub fn peak(self) -> f32 {
        f32::from_bits(self.peak_absolute_sample)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireAudioChunkError {
    ZeroChannels,
    EmptyChunk,
    MisalignedChunkSize,
    IncompleteInterleavedFrame,
    ChunkOutOfBounds,
    OutputBufferTooSmall,
}

/// Prefer the PipeWire media presentation timestamp; use monotonic callback
/// time only when the buffer does not carry a valid PTS.
pub fn resolve_pipewire_audio_timestamp(
    header_pts_ns: Option<i64>,
    fallback_ns: u64,
) -> (u64, bool) {
    resolve_pipewire_timestamp(header_pts_ns, fallback_ns)
}

/// Prefer valid PipeWire PTS metadata and otherwise use the callback's
/// monotonic timestamp. The boolean reports whether fallback was used.
pub fn resolve_pipewire_timestamp(header_pts_ns: Option<i64>, fallback_ns: u64) -> (u64, bool) {
    match header_pts_ns.filter(|timestamp| *timestamp >= 0) {
        Some(timestamp) => (timestamp as u64, false),
        None => (fallback_ns, true),
    }
}

/// Copy one interleaved F32LE PipeWire chunk into caller-owned preallocated storage.
/// The callback path can use this without allocating when `output` has enough capacity.
pub fn copy_pipewire_f32le_chunk(
    source: &[u8],
    offset: u32,
    size: u32,
    channels: u16,
    output: &mut Vec<f32>,
) -> Result<usize, PipeWireAudioChunkError> {
    if channels == 0 {
        return Err(PipeWireAudioChunkError::ZeroChannels);
    }
    if size == 0 {
        return Err(PipeWireAudioChunkError::EmptyChunk);
    }
    if !size.is_multiple_of(std::mem::size_of::<f32>() as u32) {
        return Err(PipeWireAudioChunkError::MisalignedChunkSize);
    }
    let start = usize::try_from(offset).map_err(|_| PipeWireAudioChunkError::ChunkOutOfBounds)?;
    let byte_count =
        usize::try_from(size).map_err(|_| PipeWireAudioChunkError::ChunkOutOfBounds)?;
    let end = start
        .checked_add(byte_count)
        .ok_or(PipeWireAudioChunkError::ChunkOutOfBounds)?;
    let bytes = source
        .get(start..end)
        .ok_or(PipeWireAudioChunkError::ChunkOutOfBounds)?;
    let sample_count = byte_count / std::mem::size_of::<f32>();
    if !sample_count.is_multiple_of(usize::from(channels)) {
        return Err(PipeWireAudioChunkError::IncompleteInterleavedFrame);
    }
    if output.capacity() < sample_count {
        return Err(PipeWireAudioChunkError::OutputBufferTooSmall);
    }

    output.clear();
    for sample in bytes.chunks_exact(std::mem::size_of::<f32>()) {
        output.push(f32::from_le_bytes([
            sample[0], sample[1], sample[2], sample[3],
        ]));
    }
    Ok(sample_count / usize::from(channels))
}

#[derive(Default)]
struct CaptureStats {
    callbacks: AtomicU64,
    blocks_received: AtomicU64,
    frames_per_channel: AtomicU64,
    peak_absolute_sample: AtomicU32,
    stream_node_id: AtomicU32,
    sample_rate_hz: AtomicU32,
    channels: AtomicU32,
    stream_state: AtomicU32,
    queue_overflows: AtomicU64,
    buffer_pool_starvations: AtomicU64,
    malformed_buffers: AtomicU64,
    timestamp_metadata_buffers: AtomicU64,
    timestamp_fallbacks: AtomicU64,
    recovery_attempts: AtomicU64,
    sequence: AtomicU64,
    stream_active_this_attempt: AtomicBool,
    stream_ever_active: AtomicBool,
    stream_failed: AtomicBool,
    worker_failed: AtomicBool,
    worker_error: Mutex<Option<String>>,
}

struct AudioStreamUserData {
    format: Option<AudioFormat>,
    queue: Arc<AudioBlockQueue>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
    stats: Arc<CaptureStats>,
    capture_started: Instant,
    consumer_thread: Thread,
}

/// A PipeWire audio block that returns its sample allocation to the capture
/// pool when dropped. Retaining blocks is bounded by the preallocated pool.
pub struct LinuxPipeWireAudioBlock {
    block: Option<AudioBlock>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
}

impl LinuxPipeWireAudioBlock {
    pub fn metadata(&self) -> superiorteams_media_core::audio::AudioBlockMetadata {
        self.block
            .as_ref()
            .expect("audio block is present")
            .metadata()
    }

    pub fn samples(&self) -> &[f32] {
        self.block
            .as_ref()
            .expect("audio block is present")
            .samples()
    }
}

impl Drop for LinuxPipeWireAudioBlock {
    fn drop(&mut self) {
        if let Some(block) = self.block.take() {
            let samples = block.into_samples();
            let _ = self.buffer_pool.push(samples);
        }
    }
}

/// Long-running PipeWire microphone capture. PipeWire owns a worker thread;
/// callers receive bounded, pooled blocks through [`Self::next_block`].
pub struct LinuxPipeWireAudioCapture {
    queue: Arc<AudioBlockQueue>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
    stats: Arc<CaptureStats>,
    stop_requested: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
    consumer_thread: Thread,
    captures_sink_monitor: bool,
    stopped: bool,
    _not_send: PhantomData<Rc<()>>,
}

impl LinuxPipeWireAudioCapture {
    pub fn start(target_object: &str) -> Result<Self, String> {
        Self::start_with_mode(target_object, false)
    }

    /// Capture the monitor ports of a PipeWire sink (system audio output).
    pub fn start_sink_monitor(target_object: &str) -> Result<Self, String> {
        Self::start_with_mode(target_object, true)
    }

    fn start_with_mode(target_object: &str, captures_sink_monitor: bool) -> Result<Self, String> {
        if target_object.trim().is_empty() {
            return Err("PipeWire audio target must be a node id or node name".into());
        }
        super::PIPEWIRE_INIT.call_once(pw::init);
        let queue = Arc::new(
            AudioBlockQueue::new(AUDIO_QUEUE_CAPACITY, AUDIO_MAX_SAMPLES_PER_BLOCK)
                .map_err(|error| format!("could not create bounded audio queue: {error}"))?,
        );
        let buffer_pool = Arc::new(ArrayQueue::new(AUDIO_QUEUE_CAPACITY));
        for _ in 0..AUDIO_QUEUE_CAPACITY {
            buffer_pool
                .push(Vec::with_capacity(AUDIO_MAX_SAMPLES_PER_BLOCK))
                .map_err(|_| "could not initialize audio sample buffer pool".to_owned())?;
        }
        let stats = Arc::new(CaptureStats::default());
        let stop_requested = Arc::new(AtomicBool::new(false));
        let consumer_thread = thread::current();
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let worker = {
            let queue = Arc::clone(&queue);
            let buffer_pool = Arc::clone(&buffer_pool);
            let stats = Arc::clone(&stats);
            let stop_requested = Arc::clone(&stop_requested);
            let consumer_thread = consumer_thread.clone();
            let target_object = target_object.to_owned();
            thread::Builder::new()
                .name(if captures_sink_monitor {
                    "superiorteams-pipewire-monitor".into()
                } else {
                    "superiorteams-pipewire-audio".into()
                })
                .spawn(move || {
                    run_pipewire_audio_worker(
                        &target_object,
                        captures_sink_monitor,
                        queue,
                        buffer_pool,
                        stats,
                        stop_requested,
                        consumer_thread,
                        ready_sender,
                    )
                })
                .map_err(|error| format!("could not start PipeWire audio worker: {error}"))?
        };
        match ready_receiver.recv_timeout(PIPEWIRE_STREAM_START_TIMEOUT + Duration::from_secs(1)) {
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
                return Err("PipeWire audio stream startup timed out after 5 seconds".into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = worker.join();
                return Err("PipeWire audio worker exited before stream startup".into());
            }
        }
        Ok(Self {
            queue,
            buffer_pool,
            stats,
            stop_requested,
            worker: Some(worker),
            consumer_thread,
            captures_sink_monitor,
            stopped: false,
            _not_send: PhantomData,
        })
    }

    pub fn try_next_block(&mut self) -> Option<LinuxPipeWireAudioBlock> {
        let block = self.queue.try_pop()?;
        self.record_block(&block);
        Some(LinuxPipeWireAudioBlock {
            block: Some(block),
            buffer_pool: Arc::clone(&self.buffer_pool),
        })
    }

    pub fn next_block(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<LinuxPipeWireAudioBlock>, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(block) = self.try_next_block() {
                return Ok(Some(block));
            }
            if self.stopped {
                return Ok(None);
            }
            if self.stats.worker_failed.load(Ordering::Acquire) {
                let detail = self
                    .stats
                    .worker_error
                    .lock()
                    .ok()
                    .and_then(|error| error.clone());
                return Err(
                    detail.unwrap_or_else(|| "PipeWire audio stream entered an error state".into())
                );
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(None);
            };
            if remaining.is_zero() {
                return Ok(None);
            }
            thread::park_timeout(remaining);
        }
    }

    pub fn metrics(&self) -> LinuxPipeWireAudioMetrics {
        LinuxPipeWireAudioMetrics {
            stream_node_id: self.stats.stream_node_id.load(Ordering::Relaxed),
            captures_sink_monitor: self.captures_sink_monitor,
            sample_rate_hz: self.stats.sample_rate_hz.load(Ordering::Relaxed),
            channels: u16::try_from(self.stats.channels.load(Ordering::Relaxed))
                .unwrap_or_default(),
            callbacks: self.stats.callbacks.load(Ordering::Relaxed),
            blocks_received: self.stats.blocks_received.load(Ordering::Relaxed),
            frames_per_channel: self.stats.frames_per_channel.load(Ordering::Relaxed),
            peak_absolute_sample: self.stats.peak_absolute_sample.load(Ordering::Relaxed),
            queue_overflows: self.stats.queue_overflows.load(Ordering::Relaxed),
            buffer_pool_starvations: self.stats.buffer_pool_starvations.load(Ordering::Relaxed),
            malformed_buffers: self.stats.malformed_buffers.load(Ordering::Relaxed),
            timestamp_metadata_buffers: self
                .stats
                .timestamp_metadata_buffers
                .load(Ordering::Relaxed),
            timestamp_fallbacks: self.stats.timestamp_fallbacks.load(Ordering::Relaxed),
            recovery_attempts: self.stats.recovery_attempts.load(Ordering::Relaxed),
        }
    }

    pub fn stop(&mut self) -> Result<(), String> {
        if self.stopped {
            return Ok(());
        }
        self.stop_requested.store(true, Ordering::Release);
        self.consumer_thread.unpark();
        self.stopped = true;
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "PipeWire audio worker panicked".to_owned())??;
        }
        Ok(())
    }

    fn record_block(&self, block: &AudioBlock) {
        let metadata = block.metadata();
        self.stats.blocks_received.fetch_add(1, Ordering::Relaxed);
        self.stats
            .frames_per_channel
            .fetch_add(metadata.frames_per_channel as u64, Ordering::Relaxed);
        let mut peak = self.stats.peak_absolute_sample.load(Ordering::Relaxed);
        for sample in block
            .samples()
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
        {
            let sample_bits = sample.abs().to_bits();
            while sample_bits > peak {
                match self.stats.peak_absolute_sample.compare_exchange_weak(
                    peak,
                    sample_bits,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        peak = sample_bits;
                        break;
                    }
                    Err(current) => peak = current,
                }
            }
        }
    }
}

impl Drop for LinuxPipeWireAudioCapture {
    fn drop(&mut self) {
        let _ = self.stop();
        while let Some(block) = self.try_next_block() {
            drop(block);
        }
    }
}

#[allow(clippy::too_many_arguments)] // Worker state is split by ownership and atomic update channel.
fn run_pipewire_audio_worker(
    target_object: &str,
    captures_sink_monitor: bool,
    queue: Arc<AudioBlockQueue>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
    stats: Arc<CaptureStats>,
    stop_requested: Arc<AtomicBool>,
    consumer_thread: Thread,
    ready_sender: SyncSender<Result<u32, String>>,
) -> Result<(), String> {
    let capture_started = Instant::now();
    let mut ready_sender = Some(ready_sender);
    let mut recovery_attempts = 0;
    loop {
        let result = run_pipewire_audio_worker_once(
            target_object,
            captures_sink_monitor,
            Arc::clone(&queue),
            Arc::clone(&buffer_pool),
            Arc::clone(&stats),
            Arc::clone(&stop_requested),
            consumer_thread.clone(),
            capture_started,
            ready_sender.take(),
        );
        match result {
            Ok(()) => return Ok(()),
            Err(_) if stop_requested.load(Ordering::Acquire) => return Ok(()),
            Err(error) => match choose_pipewire_audio_recovery(
                stats.stream_ever_active.load(Ordering::Acquire),
                recovery_attempts,
            ) {
                PipeWireAudioRecoveryAction::Stop => {
                    if let Ok(mut worker_error) = stats.worker_error.lock() {
                        if worker_error.is_none() {
                            *worker_error = Some(error.clone());
                        }
                    }
                    stats.worker_failed.store(true, Ordering::Release);
                    consumer_thread.unpark();
                    return Err(error);
                }
                PipeWireAudioRecoveryAction::ReconnectStream => {
                    recovery_attempts += 1;
                    stats.recovery_attempts.fetch_add(1, Ordering::Relaxed);
                    stats.stream_failed.store(false, Ordering::Release);
                    stats.stream_state.store(0, Ordering::Release);
                    stats
                        .stream_active_this_attempt
                        .store(false, Ordering::Release);
                    if let Ok(mut worker_error) = stats.worker_error.lock() {
                        *worker_error = None;
                    }
                    for _ in 0..20 {
                        if stop_requested.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            },
        }
    }
}

#[allow(clippy::too_many_arguments)] // Keep the PipeWire worker resources explicit at this boundary.
fn run_pipewire_audio_worker_once(
    target_object: &str,
    captures_sink_monitor: bool,
    queue: Arc<AudioBlockQueue>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
    stats: Arc<CaptureStats>,
    stop_requested: Arc<AtomicBool>,
    consumer_thread: Thread,
    capture_started: Instant,
    ready_sender: Option<SyncSender<Result<u32, String>>>,
) -> Result<(), String> {
    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(value) => value,
        Err(error) => {
            let reason = format!("PipeWire main loop creation failed: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };
    let context = match pw::context::ContextRc::new(&mainloop, None) {
        Ok(value) => value,
        Err(error) => {
            let reason = format!("PipeWire context creation failed: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };
    let core = match context.connect_rc(None) {
        Ok(value) => value,
        Err(error) => {
            let reason = format!("PipeWire server connection failed: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };
    let stream_name = if captures_sink_monitor {
        "SuperiorTeams Native Media Engine system audio capture"
    } else {
        "SuperiorTeams Native Media Engine microphone capture"
    };
    let stream_properties = if captures_sink_monitor {
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Communication",
            *pw::keys::TARGET_OBJECT => target_object,
            *pw::keys::STREAM_CAPTURE_SINK => "true",
        }
    } else {
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Communication",
            *pw::keys::TARGET_OBJECT => target_object,
        }
    };
    let stream = match pw::stream::StreamRc::new(core, stream_name, stream_properties) {
        Ok(value) => value,
        Err(error) => {
            let reason = format!("could not create PipeWire audio stream: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };
    let user_data = AudioStreamUserData {
        format: None,
        queue: Arc::clone(&queue),
        buffer_pool: Arc::clone(&buffer_pool),
        stats: Arc::clone(&stats),
        capture_started,
        consumer_thread,
    };
    let listener = match stream
        .add_local_listener_with_user_data(user_data)
        .state_changed(|_, user_data, _, state| {
            let state_code = match &state {
                pw::stream::StreamState::Unconnected => 0,
                pw::stream::StreamState::Connecting => 1,
                pw::stream::StreamState::Paused => 2,
                pw::stream::StreamState::Streaming => 3,
                pw::stream::StreamState::Error(_) => 4,
            };
            user_data
                .stats
                .stream_state
                .store(state_code, Ordering::Release);
            if let pw::stream::StreamState::Error(error) = &state
                && let Ok(mut worker_error) = user_data.stats.worker_error.lock()
            {
                *worker_error = Some(format!("PipeWire stream error: {error}"));
            }
            if state_code == 3 {
                user_data
                    .stats
                    .stream_active_this_attempt
                    .store(true, Ordering::Release);
                user_data
                    .stats
                    .stream_ever_active
                    .store(true, Ordering::Release);
            } else if state_code == 4
                || user_data
                    .stats
                    .stream_active_this_attempt
                    .load(Ordering::Acquire)
            {
                if let Ok(mut worker_error) = user_data.stats.worker_error.lock()
                    && worker_error.is_none()
                {
                    *worker_error = Some(format!(
                        "PipeWire stream transitioned to state {state_code} after becoming active"
                    ));
                }
                user_data.stats.stream_failed.store(true, Ordering::Release);
            }
        })
        .param_changed(|_, user_data, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Some(param) = param else {
                user_data.format = None;
                return;
            };
            let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param)
            else {
                user_data.format = None;
                return;
            };
            if media_type != spa::param::format::MediaType::Audio
                || media_subtype != spa::param::format::MediaSubtype::Raw
            {
                user_data.format = None;
                return;
            }
            let mut native_format = spa::param::audio::AudioInfoRaw::new();
            if native_format.parse(param).is_err()
                || native_format.format() != spa::param::audio::AudioFormat::F32LE
            {
                user_data.format = None;
                return;
            }
            let Ok(channels) = u16::try_from(native_format.channels()) else {
                user_data.format = None;
                return;
            };
            let Ok(format) = AudioFormat::new(native_format.rate(), channels) else {
                user_data.format = None;
                return;
            };
            user_data
                .stats
                .sample_rate_hz
                .store(format.sample_rate_hz(), Ordering::Relaxed);
            user_data
                .stats
                .channels
                .store(u32::from(format.channels()), Ordering::Relaxed);
            user_data.format = Some(format);
        })
        .process(|stream, user_data| {
            user_data.stats.callbacks.fetch_add(1, Ordering::Relaxed);
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let header = buffer.find_meta::<spa::buffer::meta::MetaHeader>();
            if header.is_some() {
                user_data
                    .stats
                    .timestamp_metadata_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if header.is_some_and(|header| {
                header
                    .flags()
                    .contains(spa::buffer::meta::MetaHeaderFlags::CORRUPTED)
            }) {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let header_pts_ns = header.map(spa::buffer::meta::MetaHeader::pts);
            let Some(data) = buffer.datas_mut().first_mut() else {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            if data
                .chunk()
                .flags()
                .contains(spa::buffer::ChunkFlags::CORRUPTED)
            {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let chunk_offset = data.chunk().offset();
            let chunk_size = data.chunk().size();
            let Some(format) = user_data.format else {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            let Some(mut samples) = user_data.buffer_pool.pop() else {
                user_data
                    .stats
                    .buffer_pool_starvations
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            let Some(source) = data.data() else {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                let _ = user_data.buffer_pool.push(samples);
                return;
            };
            if copy_pipewire_f32le_chunk(
                source,
                chunk_offset,
                chunk_size,
                format.channels(),
                &mut samples,
            )
            .is_err()
            {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                let _ = user_data.buffer_pool.push(samples);
                return;
            }
            let sequence = user_data.stats.sequence.fetch_add(1, Ordering::Relaxed);
            let callback_timestamp_ns = user_data
                .capture_started
                .elapsed()
                .as_nanos()
                .min(u128::from(u64::MAX)) as u64;
            let (timestamp_ns, used_fallback) =
                resolve_pipewire_audio_timestamp(header_pts_ns, callback_timestamp_ns);
            if used_fallback {
                user_data
                    .stats
                    .timestamp_fallbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            let block = match AudioBlock::new(sequence, timestamp_ns, format, samples) {
                Ok(block) => block,
                Err(_) => {
                    user_data
                        .stats
                        .malformed_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
            };
            match user_data.queue.try_push(block) {
                Ok(()) => user_data.consumer_thread.unpark(),
                Err(error) => {
                    user_data
                        .stats
                        .queue_overflows
                        .fetch_add(1, Ordering::Relaxed);
                    let _ = user_data.buffer_pool.push(error.block.into_samples());
                }
            }
        })
        .register()
    {
        Ok(value) => value,
        Err(error) => {
            let reason = format!("could not register PipeWire audio callbacks: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };

    let mut native_format = spa::param::audio::AudioInfoRaw::new();
    native_format.set_format(spa::param::audio::AudioFormat::F32LE);
    let format_object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: native_format.into(),
    };
    let format_bytes = match spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(format_object),
    ) {
        Ok(serialized) => serialized.0.into_inner(),
        Err(error) => {
            let reason = format!("could not serialize PipeWire audio format: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };
    let Some(format_pod) = spa::pod::Pod::from_bytes(&format_bytes) else {
        let reason = "could not build the PipeWire audio format parameter".to_owned();
        let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
        return Err(reason);
    };
    let buffer_params = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamBuffers.as_raw(),
        id: spa::param::ParamType::Buffers.as_raw(),
        properties: vec![
            spa::pod::Property::new(
                spa::sys::SPA_PARAM_BUFFERS_buffers,
                spa::pod::Value::Int(AUDIO_QUEUE_CAPACITY as i32),
            ),
            spa::pod::Property::new(
                spa::sys::SPA_PARAM_BUFFERS_metaType,
                spa::pod::Value::Int(1_i32 << spa::sys::SPA_META_Header),
            ),
        ],
    };
    let buffer_bytes = match spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(buffer_params),
    ) {
        Ok(serialized) => serialized.0.into_inner(),
        Err(error) => {
            let reason = format!("could not serialize PipeWire audio buffer parameters: {error}");
            let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
            return Err(reason);
        }
    };
    let Some(buffers_pod) = spa::pod::Pod::from_bytes(&buffer_bytes) else {
        let reason = "could not build the PipeWire audio buffer parameters".to_owned();
        let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
        return Err(reason);
    };
    let mut params = [format_pod, buffers_pod];
    if let Err(error) = stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    ) {
        let reason = format!("could not connect to PipeWire audio source: {error}");
        let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
        return Err(reason);
    }

    let startup_deadline = Instant::now() + PIPEWIRE_STREAM_START_TIMEOUT;
    while stats.stream_state.load(Ordering::Acquire) != 3
        && !stats.stream_failed.load(Ordering::Acquire)
        && !stop_requested.load(Ordering::Acquire)
        && Instant::now() < startup_deadline
    {
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)))
            < 0
        {
            stats.stream_failed.store(true, Ordering::Release);
            break;
        }
    }
    if stats.stream_state.load(Ordering::Acquire) != 3 {
        let reason = if stats.stream_failed.load(Ordering::Acquire) {
            "PipeWire audio stream failed before becoming active".to_owned()
        } else {
            "PipeWire audio stream did not become active within 5 seconds".to_owned()
        };
        let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
        drop(listener);
        drop(stream);
        return Err(reason);
    }
    let stream_node_id = stream.node_id();
    if stream_node_id == u32::MAX {
        let reason = "PipeWire audio stream became active without a node id".to_owned();
        let _ = notify_audio_worker_start(&ready_sender, Err(reason.clone()));
        drop(listener);
        drop(stream);
        return Err(reason);
    }
    stats
        .stream_node_id
        .store(stream_node_id, Ordering::Relaxed);
    if !notify_audio_worker_start(&ready_sender, Ok(stream_node_id)) {
        stop_requested.store(true, Ordering::Release);
    }
    while !stop_requested.load(Ordering::Acquire) {
        if mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)))
            < 0
        {
            stats.stream_failed.store(true, Ordering::Release);
            break;
        }
        if stats.stream_failed.load(Ordering::Acquire) {
            break;
        }
    }
    drop(listener);
    drop(stream);
    if stats.stream_failed.load(Ordering::Acquire) {
        Err("PipeWire audio stream entered an error state".into())
    } else {
        Ok(())
    }
}

fn notify_audio_worker_start(
    ready_sender: &Option<SyncSender<Result<u32, String>>>,
    result: Result<u32, String>,
) -> bool {
    ready_sender
        .as_ref()
        .is_none_or(|sender| sender.send(result).is_ok())
}

pub fn capture_pipewire_audio(
    duration: Duration,
    target_object: &str,
) -> Result<LinuxPipeWireAudioMetrics, String> {
    capture_pipewire_audio_mode(duration, target_object, false)
}

/// Capture the monitor ports of a PipeWire sink for system-audio loopback.
pub fn capture_pipewire_system_audio(
    duration: Duration,
    target_object: &str,
) -> Result<LinuxPipeWireAudioMetrics, String> {
    capture_pipewire_audio_mode(duration, target_object, true)
}

fn capture_pipewire_audio_mode(
    duration: Duration,
    target_object: &str,
    captures_sink_monitor: bool,
) -> Result<LinuxPipeWireAudioMetrics, String> {
    if duration.is_zero() {
        return Err("audio capture duration must be greater than zero".into());
    }
    let mut capture = if captures_sink_monitor {
        LinuxPipeWireAudioCapture::start_sink_monitor(target_object)?
    } else {
        LinuxPipeWireAudioCapture::start(target_object)?
    };
    let deadline = Instant::now() + duration;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        let _ = capture.next_block(remaining)?;
    }
    capture.stop()?;
    while let Some(block) = capture.try_next_block() {
        drop(block);
    }
    let metrics = capture.metrics();
    if metrics.blocks_received == 0 {
        return Err(format!(
            "PipeWire {} stream delivered no F32LE blocks during {duration:?} (callbacks={}, negotiated_rate={}, negotiated_channels={}, malformed_buffers={})",
            if captures_sink_monitor {
                "sink monitor"
            } else {
                "microphone"
            },
            metrics.callbacks,
            metrics.sample_rate_hz,
            metrics.channels,
            metrics.malformed_buffers
        ));
    }
    Ok(metrics)
}
