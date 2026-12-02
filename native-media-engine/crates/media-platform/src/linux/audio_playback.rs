use std::{
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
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
    producer_active: AtomicBool,
    stream_state: AtomicU32,
    worker_failed: AtomicBool,
}

struct PlaybackStreamData {
    stats: Arc<PlaybackStats>,
    queue: Arc<ArrayQueue<Vec<f32>>>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
    current: Option<Vec<f32>>,
    current_offset: usize,
    channels: usize,
}

/// PipeWire output with fixed-capacity sample buffers and a non-blocking
/// realtime callback. The producer owns conversion/mixing before submission.
pub struct LinuxPipeWireAudioPlayback {
    queue: Arc<ArrayQueue<Vec<f32>>>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
    stats: Arc<PlaybackStats>,
    stop_requested: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
    stopped: bool,
    _not_send: PhantomData<Rc<()>>,
}

impl LinuxPipeWireAudioPlayback {
    /// Start a 48 kHz stereo F32 PipeWire output. `target_object` may be a sink
    /// node id/name; `None` lets the session manager select the default sink.
    pub fn start(target_object: Option<&str>) -> Result<Self, String> {
        if target_object.is_some_and(|target| target.trim().is_empty()) {
            return Err("PipeWire audio playback target must not be empty".into());
        }
        super::PIPEWIRE_INIT.call_once(pw::init);
        let queue = Arc::new(ArrayQueue::new(PLAYBACK_QUEUE_CAPACITY));
        let buffer_pool = Arc::new(ArrayQueue::new(PLAYBACK_QUEUE_CAPACITY));
        for _ in 0..PLAYBACK_QUEUE_CAPACITY {
            buffer_pool
                .push(Vec::with_capacity(PLAYBACK_MAX_SAMPLES_PER_BLOCK))
                .map_err(|_| "could not initialize audio playback buffer pool".to_owned())?;
        }
        let stats = Arc::new(PlaybackStats::default());
        let stop_requested = Arc::new(AtomicBool::new(false));
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let target_object = target_object.map(str::to_owned);
        let worker = {
            let queue = Arc::clone(&queue);
            let buffer_pool = Arc::clone(&buffer_pool);
            let stats = Arc::clone(&stats);
            let stop_requested = Arc::clone(&stop_requested);
            thread::Builder::new()
                .name("superiorteams-pipewire-playback".into())
                .spawn(move || {
                    run_pipewire_playback_worker(
                        target_object.as_deref(),
                        queue,
                        buffer_pool,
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
            queue,
            buffer_pool,
            stats,
            stop_requested,
            worker: Some(worker),
            stopped: false,
            _not_send: PhantomData,
        })
    }

    /// Copy one interleaved block into a preallocated buffer without waiting.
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
        let Some(mut buffer) = self.buffer_pool.pop() else {
            self.stats
                .buffer_pool_starvations
                .fetch_add(1, Ordering::Relaxed);
            return Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty);
        };
        buffer.clear();
        buffer.extend_from_slice(samples);
        let frames = (samples.len() / usize::from(PLAYBACK_CHANNELS)) as u64;
        match self.queue.push(buffer) {
            Ok(()) => {
                self.stats
                    .frames_submitted
                    .fetch_add(frames, Ordering::Relaxed);
                self.stats.producer_active.store(true, Ordering::Release);
                Ok(())
            }
            Err(buffer) => {
                self.stats.queue_overflows.fetch_add(1, Ordering::Relaxed);
                let _ = self.buffer_pool.push(buffer);
                Err(PipeWireAudioPlaybackSubmitError::QueueFull)
            }
        }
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
        while let Some(buffer) = self.queue.pop() {
            let _ = self.buffer_pool.push(buffer);
        }
        Ok(())
    }
}

impl Drop for LinuxPipeWireAudioPlayback {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn run_pipewire_playback_worker(
    target_object: Option<&str>,
    queue: Arc<ArrayQueue<Vec<f32>>>,
    buffer_pool: Arc<ArrayQueue<Vec<f32>>>,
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
        queue: Arc::clone(&queue),
        buffer_pool: Arc::clone(&buffer_pool),
        current: None,
        current_offset: 0,
        channels: usize::from(PLAYBACK_CHANNELS),
    };
    let listener = stream
        .add_local_listener_with_user_data(user_data)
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
            let Some(mut buffer) = stream.dequeue_buffer() else {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            let Some(output) = data.data() else {
                user_data
                    .stats
                    .output_buffer_failures
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            output.fill(0);
            let Some(format) = output.len().checked_sub(output.len() % 4) else {
                return;
            };
            let requested_frames = format / 4 / user_data.channels;
            user_data
                .stats
                .frames_requested
                .fetch_add(requested_frames as u64, Ordering::Relaxed);
            let mut output_offset = 0;
            let mut frames_played = 0_u64;
            while output_offset < format {
                if user_data.current.is_none() {
                    user_data.current = user_data.queue.pop();
                    user_data.current_offset = 0;
                    if user_data.current.is_none() {
                        if user_data.stats.producer_active.load(Ordering::Acquire) {
                            user_data
                                .stats
                                .callback_underflows
                                .fetch_add(1, Ordering::Relaxed);
                            user_data.stats.callback_silence_frames.fetch_add(
                                ((format - output_offset) / 4 / user_data.channels) as u64,
                                Ordering::Relaxed,
                            );
                        }
                        break;
                    }
                }
                let Some(samples) = user_data.current.as_ref() else {
                    break;
                };
                let available = samples.len() - user_data.current_offset;
                let output_samples = (format - output_offset) / 4;
                let copy_samples = available.min(output_samples);
                for index in 0..copy_samples {
                    let bytes = samples[user_data.current_offset + index].to_le_bytes();
                    let dest = output_offset + index * 4;
                    output[dest..dest + 4].copy_from_slice(&bytes);
                }
                user_data.current_offset += copy_samples;
                output_offset += copy_samples * 4;
                frames_played += (copy_samples / user_data.channels) as u64;
                if user_data.current_offset == samples.len() {
                    if let Some(recycled) = user_data.current.take() {
                        if let Err(rejected) = user_data.buffer_pool.push(recycled) {
                            // The pool has one vacant slot for every buffer currently in use.
                            // Preserve the realtime callback if that invariant is ever violated.
                            std::mem::forget(rejected);
                            user_data
                                .stats
                                .output_buffer_failures
                                .fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    user_data.current_offset = 0;
                }
            }
            user_data
                .stats
                .frames_played
                .fetch_add(frames_played, Ordering::Relaxed);
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = (user_data.channels * 4) as i32;
            *chunk.size_mut() = format as u32;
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
pub fn play_pipewire_tone(
    duration: Duration,
    target_object: Option<&str>,
) -> Result<LinuxPipeWireAudioPlaybackMetrics, String> {
    if duration.is_zero() {
        return Err("audio playback duration must be greater than zero".into());
    }
    let mut playback = LinuxPipeWireAudioPlayback::start(target_object)?;
    let mut samples = Vec::with_capacity(2400);
    let mut phase = 0.0_f32;
    let phase_step = std::f32::consts::TAU * 440.0 / PLAYBACK_SAMPLE_RATE_HZ as f32;
    for _ in 0..1200 {
        let sample = phase.sin() * 0.12;
        samples.push(sample);
        samples.push(sample);
        phase += phase_step;
        if phase >= std::f32::consts::TAU {
            phase -= std::f32::consts::TAU;
        }
    }
    let deadline = Instant::now() + duration;
    let block_period = Duration::from_millis(25);
    let mut next_submit = Instant::now();
    for _ in 0..PLAYBACK_QUEUE_CAPACITY {
        if next_submit >= deadline {
            break;
        }
        submit_tone_block(&playback, &samples)?;
        next_submit += block_period;
    }
    while next_submit < deadline {
        if let Some(wait) = next_submit.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
        match playback.try_submit_interleaved(&samples) {
            Ok(()) => next_submit += block_period,
            Err(PipeWireAudioPlaybackSubmitError::QueueFull)
            | Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => {
                next_submit = Instant::now() + block_period;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    playback.finish_input();
    let drain_deadline = Instant::now() + Duration::from_secs(1);
    while playback.metrics().frames_played < playback.metrics().frames_submitted
        && Instant::now() < drain_deadline
    {
        thread::sleep(Duration::from_millis(2));
    }
    playback.stop()?;
    let metrics = playback.metrics();
    if metrics.frames_played == 0 {
        return Err("PipeWire playback produced no output frames".into());
    }
    if metrics.frames_played != metrics.frames_submitted {
        return Err(format!(
            "PipeWire playback stopped after emitting {} of {} submitted frames",
            metrics.frames_played, metrics.frames_submitted
        ));
    }
    Ok(metrics)
}

fn submit_tone_block(playback: &LinuxPipeWireAudioPlayback, samples: &[f32]) -> Result<(), String> {
    loop {
        match playback.try_submit_interleaved(samples) {
            Ok(()) => return Ok(()),
            Err(PipeWireAudioPlaybackSubmitError::QueueFull)
            | Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}
