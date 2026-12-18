use std::{
    cell::UnsafeCell,
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle, Thread},
    time::{Duration, Instant},
};

use crate::linux_model::{PipeWireAudioRecoveryAction, choose_pipewire_audio_recovery};
use crossbeam_queue::ArrayQueue;
use pipewire as pw;
use pw::{properties::properties, spa};
use superiorteams_media_core::audio::{
    AudioBlock, AudioBlockQueue, AudioFormat, NativeAudioSamples,
};
use superiorteams_media_core::clock::TimestampClockDomain;

const AUDIO_QUEUE_CAPACITY: usize = 16;
const AUDIO_MAX_SAMPLES_PER_BLOCK: usize = 16_384;
const PIPEWIRE_STREAM_START_TIMEOUT: Duration = Duration::from_secs(5);
const PIPEWIRE_GRAPH_CLOCK_HOST_TOLERANCE_NS: u64 = 250_000_000;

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
    pub native_buffers_held: u64,
    pub native_buffers_released: u64,
    pub release_queue_overflows: u64,
    pub malformed_buffers: u64,
    pub timestamp_metadata_buffers: u64,
    /// Buffers normalized from per-stream capture delay into PipeWire's graph clock.
    pub timestamp_pipewire_clock_buffers: u64,
    /// Buffers timestamped by the host monotonic clock because graph time was stale or invalid.
    pub timestamp_host_monotonic_fallback_buffers: u64,
    pub timestamp_fallbacks: u64,
    pub recovery_attempts: u64,
}

impl LinuxPipeWireAudioMetrics {
    pub fn peak(self) -> f32 {
        f32::from_bits(self.peak_absolute_sample)
    }
}

/// Prefer the PipeWire media presentation timestamp; use monotonic callback
/// time only when the buffer does not carry a valid PTS.
pub fn resolve_pipewire_audio_timestamp(
    header_pts_ns: Option<i64>,
    fallback_ns: u64,
) -> (u64, bool) {
    resolve_pipewire_timestamp(header_pts_ns, fallback_ns)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireTimestampSource {
    BufferMetadata,
    GraphClock,
    HostMonotonicFallback,
    LocalFallback,
}

/// PipeWire's graph-clock report sampled for one capture callback. `delay`
/// represents the time already traveled from a capture device to this stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PipeWireGraphTime {
    pub graph_now_ns: i64,
    pub host_now_ns: Option<i64>,
    pub delay_ticks: i64,
    pub rate_num: u32,
    pub rate_denom: u32,
}

pub(super) fn sample_pipewire_graph_time(stream: &pw::stream::Stream) -> Option<PipeWireGraphTime> {
    let time = stream.time().ok()?;
    let rate = time.as_raw().rate;
    Some(PipeWireGraphTime {
        graph_now_ns: time.now(),
        host_now_ns: host_monotonic_now_ns(),
        delay_ticks: time.delay(),
        rate_num: rate.num,
        rate_denom: rate.denom,
    })
}

fn host_monotonic_now_ns() -> Option<i64> {
    let mut time = std::mem::MaybeUninit::<libc::timespec>::zeroed();
    // SAFETY: clock_gettime initializes the timespec on success and does not
    // retain the pointer. CLOCK_MONOTONIC is available on supported Linux hosts.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, time.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: the successful clock_gettime call initialized the timespec.
    let time = unsafe { time.assume_init() };
    let nanoseconds = i128::from(time.tv_sec)
        .saturating_mul(1_000_000_000)
        .saturating_add(i128::from(time.tv_nsec));
    i64::try_from(nanoseconds).ok()
}

/// Convert the current capture stream time into the shared PipeWire graph
/// clock. PTS remains available as a stream-relative fallback when the graph
/// does not provide a valid time report.
pub fn resolve_pipewire_capture_timestamp(
    header_pts_ns: Option<i64>,
    graph_time: Option<PipeWireGraphTime>,
    fallback_ns: u64,
) -> (u64, PipeWireTimestampSource) {
    if let Some(time) = graph_time {
        let valid_rate = time.rate_num > 0 && time.rate_denom > 0;
        let delay_ns = valid_rate.then(|| {
            i128::from(time.delay_ticks)
                .saturating_mul(i128::from(time.rate_num))
                .saturating_mul(1_000_000_000)
                / i128::from(time.rate_denom)
        });
        let host_now_ns = time.host_now_ns.filter(|timestamp| *timestamp >= 0);
        let graph_clock_is_current = valid_rate
            && time.graph_now_ns >= 0
            && host_now_ns.is_none_or(|host_now_ns| {
                i128::from(time.graph_now_ns)
                    .saturating_sub(i128::from(host_now_ns))
                    .unsigned_abs()
                    <= u128::from(PIPEWIRE_GRAPH_CLOCK_HOST_TOLERANCE_NS)
            });
        if graph_clock_is_current {
            let capture_timestamp_ns =
                i128::from(time.graph_now_ns).saturating_sub(delay_ns.unwrap_or_default());
            if let Ok(timestamp_ns) = u64::try_from(capture_timestamp_ns) {
                return (timestamp_ns, PipeWireTimestampSource::GraphClock);
            }
        }
        if valid_rate && let Some(host_now_ns) = host_now_ns {
            let capture_timestamp_ns =
                i128::from(host_now_ns).saturating_sub(delay_ns.unwrap_or_default());
            if let Ok(timestamp_ns) = u64::try_from(capture_timestamp_ns) {
                return (timestamp_ns, PipeWireTimestampSource::HostMonotonicFallback);
            }
        }
    }

    resolve_pipewire_timestamp_with_clock(header_pts_ns, None, fallback_ns)
}

pub fn resolve_pipewire_timestamp_with_clock(
    header_pts_ns: Option<i64>,
    graph_clock_ns: Option<i64>,
    fallback_ns: u64,
) -> (u64, PipeWireTimestampSource) {
    if let Some(timestamp) = header_pts_ns.filter(|timestamp| *timestamp >= 0) {
        (timestamp as u64, PipeWireTimestampSource::BufferMetadata)
    } else if let Some(timestamp) = graph_clock_ns.filter(|timestamp| *timestamp >= 0) {
        (timestamp as u64, PipeWireTimestampSource::GraphClock)
    } else {
        (fallback_ns, PipeWireTimestampSource::LocalFallback)
    }
}

/// Prefer valid PipeWire PTS metadata and otherwise use the callback's
/// monotonic timestamp. The boolean reports whether fallback was used.
pub fn resolve_pipewire_timestamp(header_pts_ns: Option<i64>, fallback_ns: u64) -> (u64, bool) {
    match header_pts_ns.filter(|timestamp| *timestamp >= 0) {
        Some(timestamp) => (timestamp as u64, false),
        None => (fallback_ns, true),
    }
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
    native_buffers_held: AtomicU64,
    native_buffers_released: AtomicU64,
    release_queue_overflows: AtomicU64,
    malformed_buffers: AtomicU64,
    timestamp_metadata_buffers: AtomicU64,
    timestamp_pipewire_clock_buffers: AtomicU64,
    timestamp_host_monotonic_fallback_buffers: AtomicU64,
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
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding_buffers: Arc<AtomicUsize>,
    stop_requested: Arc<AtomicBool>,
    stats: Arc<CaptureStats>,
    capture_started: Instant,
    consumer_thread: Thread,
}

/// Retains the PipeWire-owned F32LE allocation while an AudioBlock references
/// it. The PipeWire worker requeues `buffer_id` only after this resource drops.
struct PipeWireAudioSamples {
    samples: UnsafeCell<PipeWireAudioSampleView>,
    buffer_id: usize,
    release_queue: Arc<ArrayQueue<usize>>,
    leased: AtomicBool,
    stats: Arc<CaptureStats>,
}

#[derive(Clone, Copy, Default)]
struct PipeWireAudioSampleView {
    samples: usize,
    sample_count: usize,
}

impl PipeWireAudioSamples {
    fn new(
        buffer_id: usize,
        release_queue: Arc<ArrayQueue<usize>>,
        stats: Arc<CaptureStats>,
    ) -> Self {
        Self {
            samples: UnsafeCell::new(PipeWireAudioSampleView::default()),
            buffer_id,
            release_queue,
            leased: AtomicBool::new(false),
            stats,
        }
    }

    /// # Safety
    /// The PipeWire buffer must be dequeued, and its persistent Arc slot must
    /// have no sample lease (strong count is exactly the user_data owner).
    unsafe fn update(&self, samples: usize, sample_count: usize) {
        // SAFETY: guaranteed by the caller's buffer-lease and strong-count gate.
        unsafe {
            *self.samples.get() = PipeWireAudioSampleView {
                samples,
                sample_count,
            };
        }
    }

    fn activate_lease(&self) -> bool {
        self.leased
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

// SAFETY: PipeWire does not reuse or mutate a dequeued input buffer until the
// owner worker queues its buffer id after the final Arc lease is dropped.
unsafe impl Send for PipeWireAudioSamples {}
unsafe impl Sync for PipeWireAudioSamples {}

impl NativeAudioSamples for PipeWireAudioSamples {
    fn samples(&self) -> &[f32] {
        // SAFETY: a block only exposes its slot while leased. The worker may
        // update the view only after this block drops and the buffer is dequeued.
        let view = unsafe { *self.samples.get() };
        unsafe { std::slice::from_raw_parts(view.samples as *const f32, view.sample_count) }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn release_lease(&self) {
        if !self.leased.swap(false, Ordering::AcqRel) {
            return;
        }
        if self.release_queue.push(self.buffer_id).is_err() {
            // Queue capacity equals the negotiated upper bound on outstanding
            // PipeWire buffers. Keep the lease marked active if it breaks.
            self.leased.store(true, Ordering::Release);
            self.stats
                .release_queue_overflows
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct DequeuedPipeWireBuffer<'a> {
    stream: &'a pw::stream::Stream,
    buffer_id: usize,
    retained: bool,
}

impl<'a> DequeuedPipeWireBuffer<'a> {
    fn dequeue(stream: &'a pw::stream::Stream) -> Option<Self> {
        // SAFETY: the returned buffer is immediately wrapped and either
        // requeued by Drop or transferred to one native sample lease.
        let buffer = unsafe { stream.dequeue_raw_buffer() };
        (!buffer.is_null()).then_some(Self {
            stream,
            buffer_id: buffer as usize,
            retained: false,
        })
    }

    fn raw(&self) -> *mut pw::sys::pw_buffer {
        self.buffer_id as *mut pw::sys::pw_buffer
    }

    fn retain(&mut self) {
        self.retained = true;
    }
}

impl Drop for DequeuedPipeWireBuffer<'_> {
    fn drop(&mut self) {
        if !self.retained {
            // SAFETY: this id came from dequeue_raw_buffer on this stream and
            // has not been transferred to a native sample lease.
            unsafe { self.stream.queue_raw_buffer(self.raw()) };
        }
    }
}

/// Return the strong count for a persistent Arc held only through a raw
/// `pw_buffer.user_data` pointer, excluding this temporary observation Arc.
unsafe fn pipewire_slot_strong_count(slot: *const PipeWireAudioSamples) -> usize {
    // SAFETY: caller guarantees that PipeWire still owns the raw Arc pointer.
    unsafe { Arc::increment_strong_count(slot) };
    // SAFETY: balances the increment above without consuming the owner Arc.
    let observer = unsafe { Arc::from_raw(slot) };
    let count = Arc::strong_count(&observer) - 1;
    drop(observer);
    count
}

unsafe fn raw_audio_buffer_view(
    buffer: *mut pw::sys::pw_buffer,
) -> Option<(usize, usize, Option<i64>, bool, bool)> {
    // SAFETY: caller passes a live buffer dequeued from PipeWire and holds it
    // until either this function's result is leased or the guard requeues it.
    let spa_buffer = unsafe { (*buffer).buffer };
    if spa_buffer.is_null() || unsafe { (*spa_buffer).n_datas != 1 } {
        return None;
    }
    let data = unsafe { (*spa_buffer).datas };
    if data.is_null() {
        return None;
    }
    let data = unsafe { &*data };
    let chunk = data.chunk;
    if chunk.is_null() {
        return None;
    }
    let chunk = unsafe { &*chunk };

    let header = unsafe {
        pw::spa::sys::spa_buffer_find_meta_data(
            spa_buffer,
            pw::spa::sys::SPA_META_Header,
            std::mem::size_of::<pw::spa::sys::spa_meta_header>(),
        )
    };
    let header_present = !header.is_null();
    let (pts, corrupted_header) = if header.is_null() {
        (None, false)
    } else {
        let header = unsafe { &*(header as *const pw::spa::sys::spa_meta_header) };
        let flags = spa::buffer::meta::MetaHeaderFlags::from_bits_retain(header.flags);
        (
            Some(header.pts),
            flags.contains(spa::buffer::meta::MetaHeaderFlags::CORRUPTED),
        )
    };
    let chunk_flags = spa::buffer::ChunkFlags::from_bits_retain(chunk.flags);
    if corrupted_header || chunk_flags.contains(spa::buffer::ChunkFlags::CORRUPTED) {
        return Some((0, 0, pts, true, header_present));
    }
    if !matches!(
        spa::buffer::DataType::from_raw(data.type_),
        spa::buffer::DataType::MemPtr | spa::buffer::DataType::MemFd
    ) || data.data.is_null()
    {
        return None;
    }

    let offset = usize::try_from(chunk.offset).ok()?;
    let size = usize::try_from(chunk.size).ok()?;
    let end = offset.checked_add(size)?;
    if end > usize::try_from(data.maxsize).ok()? || size == 0 || !size.is_multiple_of(4) {
        return None;
    }
    let samples = unsafe { (data.data as *const u8).add(offset) } as usize;
    if !samples.is_multiple_of(std::mem::align_of::<f32>()) {
        return None;
    }
    Some((
        samples,
        size / std::mem::size_of::<f32>(),
        pts,
        false,
        header_present,
    ))
}

/// A PipeWire audio block that retains its native buffer until dropped.
/// Outstanding blocks are bounded by PipeWire's negotiated buffer pool.
pub struct LinuxPipeWireAudioBlock {
    block: Option<AudioBlock>,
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
        self.block.take();
    }
}

/// Long-running PipeWire microphone capture. PipeWire owns a worker thread;
/// callers receive bounded native-buffer leases through [`Self::next_block`].
pub struct LinuxPipeWireAudioCapture {
    queue: Arc<AudioBlockQueue>,
    outstanding_buffers: Arc<AtomicUsize>,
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
        let release_queue = Arc::new(ArrayQueue::new(AUDIO_QUEUE_CAPACITY));
        let outstanding_buffers = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(CaptureStats::default());
        let stop_requested = Arc::new(AtomicBool::new(false));
        let consumer_thread = thread::current();
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let worker = {
            let queue = Arc::clone(&queue);
            let release_queue = Arc::clone(&release_queue);
            let outstanding_buffers = Arc::clone(&outstanding_buffers);
            let stats = Arc::clone(&stats);
            let stop_requested = Arc::clone(&stop_requested);
            let consumer_thread = consumer_thread.clone();
            let target_object = target_object.to_owned();
            thread::Builder::new()
                .name(if captures_sink_monitor {
                    "st-pw-monitor".into()
                } else {
                    "st-pw-capture".into()
                })
                .spawn(move || {
                    run_pipewire_audio_worker(
                        &target_object,
                        captures_sink_monitor,
                        queue,
                        release_queue,
                        outstanding_buffers,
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
            outstanding_buffers,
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
        Some(LinuxPipeWireAudioBlock { block: Some(block) })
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
            native_buffers_held: self.stats.native_buffers_held.load(Ordering::Relaxed),
            native_buffers_released: self.stats.native_buffers_released.load(Ordering::Relaxed),
            release_queue_overflows: self.stats.release_queue_overflows.load(Ordering::Relaxed),
            malformed_buffers: self.stats.malformed_buffers.load(Ordering::Relaxed),
            timestamp_metadata_buffers: self
                .stats
                .timestamp_metadata_buffers
                .load(Ordering::Relaxed),
            timestamp_pipewire_clock_buffers: self
                .stats
                .timestamp_pipewire_clock_buffers
                .load(Ordering::Relaxed),
            timestamp_host_monotonic_fallback_buffers: self
                .stats
                .timestamp_host_monotonic_fallback_buffers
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
        while let Some(block) = self.queue.try_pop() {
            drop(block);
        }
        let release_deadline = Instant::now() + Duration::from_millis(200);
        while self.outstanding_buffers.load(Ordering::Acquire) > 0
            && Instant::now() < release_deadline
        {
            thread::sleep(Duration::from_millis(2));
        }
        if self.outstanding_buffers.load(Ordering::Acquire) > 0 {
            return Err(format!(
                "PipeWire audio stop is waiting for {} retained native buffer(s); drop their blocks and call stop again",
                self.outstanding_buffers.load(Ordering::Relaxed)
            ));
        }
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "PipeWire audio worker panicked".to_owned())??;
        }
        self.stopped = true;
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
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding_buffers: Arc<AtomicUsize>,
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
            Arc::clone(&release_queue),
            Arc::clone(&outstanding_buffers),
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
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding_buffers: Arc<AtomicUsize>,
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
        release_queue: Arc::clone(&release_queue),
        outstanding_buffers: Arc::clone(&outstanding_buffers),
        stop_requested: Arc::clone(&stop_requested),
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
        .add_buffer(|_, user_data, buffer| {
            if buffer.is_null() {
                return;
            }
            // Allocate once per PipeWire buffer, outside the real-time process
            // callback. The slot remains owned by pw_buffer.user_data until
            // PipeWire invokes remove_buffer.
            let samples = Arc::new(PipeWireAudioSamples::new(
                buffer as usize,
                Arc::clone(&user_data.release_queue),
                Arc::clone(&user_data.stats),
            ));
            unsafe { (*buffer).user_data = Arc::into_raw(samples).cast_mut().cast() };
        })
        .remove_buffer(|_, _, buffer| {
            if buffer.is_null() {
                return;
            }
            let slot = unsafe { (*buffer).user_data.cast::<PipeWireAudioSamples>() };
            if !slot.is_null() {
                // Stream teardown/removal is ordered after a buffer is no
                // longer in use. A retained Arc would indicate a lifecycle bug.
                debug_assert_eq!(unsafe { pipewire_slot_strong_count(slot) }, 1);
                unsafe {
                    (*buffer).user_data = std::ptr::null_mut();
                    drop(Arc::from_raw(slot));
                }
            }
        })
        .process(|stream, user_data| {
            user_data.stats.callbacks.fetch_add(1, Ordering::Relaxed);
            let Some(mut buffer) = DequeuedPipeWireBuffer::dequeue(stream) else {
                user_data
                    .stats
                    .buffer_pool_starvations
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            if user_data.stop_requested.load(Ordering::Acquire) {
                return;
            }
            // SAFETY: `buffer` retains this dequeued PipeWire allocation until
            // it is explicitly transferred to the sample lease below.
            let view = unsafe { raw_audio_buffer_view(buffer.raw()) };
            let Some((sample_ptr, sample_count, header_pts_ns, corrupted, has_header)) = view
            else {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            if has_header {
                user_data
                    .stats
                    .timestamp_metadata_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if corrupted {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let Some(format) = user_data.format else {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };
            if !cfg!(target_endian = "little")
                || sample_count > AUDIO_MAX_SAMPLES_PER_BLOCK
                || !sample_count.is_multiple_of(usize::from(format.channels()))
            {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let sequence = user_data.stats.sequence.fetch_add(1, Ordering::Relaxed);
            let callback_timestamp_ns = user_data
                .capture_started
                .elapsed()
                .as_nanos()
                .min(u128::from(u64::MAX)) as u64;
            let graph_time = sample_pipewire_graph_time(stream);
            let (timestamp_ns, timestamp_source) = resolve_pipewire_capture_timestamp(
                header_pts_ns,
                graph_time,
                callback_timestamp_ns,
            );
            if timestamp_source == PipeWireTimestampSource::GraphClock {
                user_data
                    .stats
                    .timestamp_pipewire_clock_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if timestamp_source == PipeWireTimestampSource::HostMonotonicFallback {
                user_data
                    .stats
                    .timestamp_host_monotonic_fallback_buffers
                    .fetch_add(1, Ordering::Relaxed);
            }
            if matches!(
                timestamp_source,
                PipeWireTimestampSource::HostMonotonicFallback
                    | PipeWireTimestampSource::LocalFallback
            ) {
                user_data
                    .stats
                    .timestamp_fallbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            let slot = unsafe { (*buffer.raw()).user_data.cast::<PipeWireAudioSamples>() };
            if slot.is_null() {
                user_data
                    .stats
                    .malformed_buffers
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            // A persistent slot is created in add_buffer. It is reusable only
            // when its user_data Arc is the sole owner and no lease is active.
            if unsafe { pipewire_slot_strong_count(slot) } != 1 {
                user_data
                    .stats
                    .buffer_pool_starvations
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let slot_ref = unsafe { &*slot };
            unsafe { slot_ref.update(sample_ptr, sample_count) };
            if !slot_ref.activate_lease() {
                user_data
                    .stats
                    .buffer_pool_starvations
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            user_data.outstanding_buffers.fetch_add(1, Ordering::AcqRel);
            user_data
                .stats
                .native_buffers_held
                .fetch_add(1, Ordering::Relaxed);
            unsafe { Arc::increment_strong_count(slot) };
            let samples: Arc<dyn NativeAudioSamples> = unsafe { Arc::from_raw(slot) };
            let release_on_error = Arc::clone(&samples);
            buffer.retain();
            let clock_domain = match timestamp_source {
                PipeWireTimestampSource::BufferMetadata => {
                    let node_id = user_data.stats.stream_node_id.load(Ordering::Relaxed);
                    if node_id == u32::MAX {
                        TimestampClockDomain::Unknown
                    } else {
                        TimestampClockDomain::StreamPresentation(u64::from(node_id))
                    }
                }
                PipeWireTimestampSource::GraphClock
                | PipeWireTimestampSource::HostMonotonicFallback => {
                    TimestampClockDomain::SystemMonotonic
                }
                PipeWireTimestampSource::LocalFallback => TimestampClockDomain::Unknown,
            };
            let block = match AudioBlock::from_native_with_clock_domain(
                sequence,
                timestamp_ns,
                clock_domain,
                format,
                samples,
            ) {
                Ok(block) => block,
                Err(_) => {
                    release_on_error.release_lease();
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
                    drop(error.block);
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

    let mut release_pending = Vec::with_capacity(AUDIO_QUEUE_CAPACITY);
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
                // Older libspa bindings omit this generated enum symbol even
                // though the C SPA enum includes it immediately after dataType.
                spa::sys::SPA_PARAM_BUFFERS_dataType + 1,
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
        requeue_released_audio_buffers(
            &stream,
            &release_queue,
            &mut release_pending,
            &outstanding_buffers,
            &stats,
        );
        if stats.stream_failed.load(Ordering::Acquire) {
            break;
        }
    }
    if stop_requested.load(Ordering::Acquire) {
        while let Some(block) = queue.try_pop() {
            drop(block);
        }
    }
    while outstanding_buffers.load(Ordering::Acquire) > 0 {
        requeue_released_audio_buffers(
            &stream,
            &release_queue,
            &mut release_pending,
            &outstanding_buffers,
            &stats,
        );
        if outstanding_buffers.load(Ordering::Acquire) > 0 {
            let _ = mainloop
                .loop_()
                .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(10)));
        }
    }
    requeue_released_audio_buffers(
        &stream,
        &release_queue,
        &mut release_pending,
        &outstanding_buffers,
        &stats,
    );
    drop(listener);
    drop(stream);
    if stats.stream_failed.load(Ordering::Acquire) {
        Err("PipeWire audio stream entered an error state".into())
    } else {
        Ok(())
    }
}

fn requeue_released_audio_buffers(
    stream: &pw::stream::Stream,
    release_queue: &ArrayQueue<usize>,
    release_pending: &mut Vec<usize>,
    outstanding_buffers: &AtomicUsize,
    stats: &CaptureStats,
) {
    while let Some(buffer_id) = release_queue.pop() {
        release_pending.push(buffer_id);
    }
    release_pending.retain(|buffer_id| {
        let raw = *buffer_id as *mut pw::sys::pw_buffer;
        // SAFETY: the persistent slot remains owned by this live pw_buffer;
        // the block's Arc count reaches one after its Drop completes.
        let slot = unsafe { (*raw).user_data.cast::<PipeWireAudioSamples>() };
        if slot.is_null() || unsafe { pipewire_slot_strong_count(slot) } != 1 {
            return true;
        }
        // SAFETY: each id is emitted once by the lease for a buffer dequeued
        // from this still-live stream, and is not reused before this call.
        unsafe { stream.queue_raw_buffer(raw) };
        outstanding_buffers.fetch_sub(1, Ordering::AcqRel);
        stats
            .native_buffers_released
            .fetch_add(1, Ordering::Relaxed);
        false
    });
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
