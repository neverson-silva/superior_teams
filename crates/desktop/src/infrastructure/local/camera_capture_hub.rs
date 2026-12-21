//! Shared camera capture host.
//!
//! One native capture session per camera is owned by a dedicated host thread
//! (native capture sessions are not `Send`, so they never leave the thread that
//! opened them). Consumers receive cloned [`VideoFrame`]s, which are `Send`
//! by contract, through bounded queues:
//!
//! ```text
//! Camera capture session (host thread)
//!        |
//!        +--> pre-join preview consumer   (effects + RenderImage for the UI)
//!        +--> meeting video source        (encoder / WebRTC publisher)
//! ```
//!
//! Dropping the preview consumer does **not** stop the camera. While a join is
//! connecting, a [`CameraLease`] keeps the host alive without any frame
//! consumer, so the meeting video source can attach to the already running
//! capture instead of restarting the camera. When the last subscriber and the
//! last lease are gone the host stops the session and releases the device.

use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle, Thread},
    time::{Duration, Instant},
};

use superiorteams_media_engine::{
    NativeMediaEngine, VideoCaptureRequest, VideoCaptureSession, VideoIoError, VideoSourceId,
    core::{frame::VideoFrame, video_queue::VideoFrameQueue},
};

/// Frames queued per consumer. A slow consumer drops frames instead of making
/// the capture thread or the other consumer wait.
const SUBSCRIBER_QUEUE_FRAMES: usize = 1;
/// Poll interval while somebody consumes frames. The native capture API is
/// non-blocking; 30 fps delivers a frame every ~33 ms.
const ACTIVE_POLL: Duration = Duration::from_millis(4);
/// With no frame consumer (a lease only) the thread just drains the native
/// queue at a low rate so producer buffers are returned.
const IDLE_DRAIN: Duration = Duration::from_millis(100);
#[cfg(target_os = "linux")]
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(target_os = "linux")]
const FRAME_STALL_TIMEOUT: Duration = Duration::from_secs(3);

static HOSTS_OPENED: AtomicU64 = AtomicU64::new(0);
static NEXT_SUBSCRIBER: AtomicU64 = AtomicU64::new(1);

struct HostState {
    subscribers: Vec<(u64, Arc<VideoFrameQueue>)>,
    stopping: bool,
    failure: Option<String>,
}

struct HostShared {
    key: String,
    state: Mutex<HostState>,
    leases: AtomicUsize,
    wake: Mutex<Option<Thread>>,
    alive: AtomicBool,
}

impl HostShared {
    fn state(&self) -> std::sync::MutexGuard<'_, HostState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn unpark(&self) {
        if let Some(thread) = self
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            thread.unpark();
        }
    }

    /// Stops the host when nobody needs the camera. Decided under the state
    /// lock so it cannot race with a late `subscribe`.
    fn stop_if_unused(&self) {
        let Ok(mut state) = self.state.try_lock() else {
            // The capture thread checks the same condition after waking. Never
            // make dropping a lease wait on frame fan-out from the UI thread.
            self.unpark();
            return;
        };
        if state.subscribers.is_empty()
            && self.leases.load(Ordering::Acquire) == 0
            && !state.stopping
        {
            state.stopping = true;
            drop(state);
            self.unpark();
        }
    }

    /// Registers a consumer unless the host is already shutting down.
    fn subscribe(self: &Arc<Self>) -> Option<CameraSubscription> {
        let queue = Arc::new(
            VideoFrameQueue::new(SUBSCRIBER_QUEUE_FRAMES)
                .expect("camera subscriber queue capacity is non-zero"),
        );
        let id = NEXT_SUBSCRIBER.fetch_add(1, Ordering::Relaxed);
        {
            let mut state = self.state();
            if state.stopping || !self.alive.load(Ordering::Acquire) {
                return None;
            }
            state.subscribers.push((id, Arc::clone(&queue)));
        }
        self.unpark();
        Some(CameraSubscription {
            shared: Arc::clone(self),
            id,
            queue,
            released: false,
        })
    }
}

struct HostHandle {
    shared: Arc<HostShared>,
    thread: Option<JoinHandle<()>>,
}

fn hub() -> &'static Mutex<Option<HostHandle>> {
    static HUB: OnceLock<Mutex<Option<HostHandle>>> = OnceLock::new();
    HUB.get_or_init(|| Mutex::new(None))
}

fn lock_hub() -> std::sync::MutexGuard<'static, Option<HostHandle>> {
    hub()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn camera_key(camera_id: Option<&str>) -> String {
    camera_id
        .filter(|id| !id.is_empty() && *id != "default-camera")
        .unwrap_or_default()
        .to_owned()
}

fn trace(event: &str, fields: &str) {
    crate::startup_trace::meeting_event(
        "camera_hub",
        0,
        "camera-hub",
        &format!("event={event} {fields}"),
    );
}

/// A frame consumer of the shared capture. It is itself a
/// [`VideoCaptureSession`], so existing preview and encoder loops use it
/// unchanged. Dropping or stopping it detaches the consumer only.
pub(crate) struct CameraSubscription {
    shared: Arc<HostShared>,
    id: u64,
    queue: Arc<VideoFrameQueue>,
    released: bool,
}

impl CameraSubscription {
    fn release(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        self.shared
            .state()
            .subscribers
            .retain(|(id, _)| *id != self.id);
        while self.queue.try_pop().is_some() {}
        self.shared.stop_if_unused();
    }
}

impl VideoCaptureSession for CameraSubscription {
    fn try_next_frame(&mut self) -> Result<Option<VideoFrame>, VideoIoError> {
        if let Some(frame) = self.queue.try_pop() {
            return Ok(Some(frame));
        }
        if self.shared.alive.load(Ordering::Acquire) {
            return Ok(None);
        }
        Err(VideoIoError::Adapter(
            self.shared
                .state()
                .failure
                .clone()
                .unwrap_or_else(|| "camera capture stopped".to_owned()),
        ))
    }

    fn stop(&mut self) -> Result<(), VideoIoError> {
        self.release();
        Ok(())
    }
}

impl Drop for CameraSubscription {
    fn drop(&mut self) {
        self.release();
    }
}

/// Keeps the capture running without consuming frames (join handoff). Dropping
/// it releases the camera when no consumer remains.
pub(crate) struct CameraLease {
    shared: Arc<HostShared>,
}

impl Drop for CameraLease {
    fn drop(&mut self) {
        let _ = self
            .shared
            .leases
            .try_update(Ordering::AcqRel, Ordering::Acquire, |leases| {
                Some(leases.saturating_sub(1))
            });
        self.shared.stop_if_unused();
        trace("lease_released", &format!("sessions={}", active_sessions()));
    }
}

/// Holds the already running capture for `camera_id`, if any. It never opens a
/// camera.
pub(crate) fn hold(camera_id: Option<&str>) -> Option<CameraLease> {
    let key = camera_key(camera_id);
    // Called from the UI thread: never wait behind a camera that is opening.
    // Without a lease the call simply opens the camera itself.
    let guard = hub().try_lock().ok()?;
    let host = guard.as_ref()?;
    if host.shared.key != key || !host.shared.alive.load(Ordering::Acquire) {
        return None;
    }
    {
        let state = host.shared.state.try_lock().ok()?;
        if state.stopping {
            return None;
        }
        host.shared.leases.fetch_add(1, Ordering::AcqRel);
    }
    trace("lease_acquired", &format!("sessions={}", active_sessions()));
    Some(CameraLease {
        shared: Arc::clone(&host.shared),
    })
}

/// Number of live native camera capture sessions owned by the hub (0 or 1).
pub(crate) fn active_sessions() -> usize {
    hub()
        .try_lock()
        .map_or(0, |guard| active_sessions_locked(&guard))
}

/// Total number of native camera sessions opened since process start.
pub(crate) fn sessions_opened() -> u64 {
    HOSTS_OPENED.load(Ordering::Relaxed)
}

/// Attaches a consumer to the capture of `camera_id`, opening the camera only
/// when no live session for it exists. Blocks while the device opens, so call
/// it from a blocking worker, never from the UI thread.
pub(crate) fn acquire(camera_id: Option<&str>) -> Result<CameraSubscription, String> {
    acquire_if_current(camera_id, || true)
}

pub(crate) fn acquire_if_current(
    camera_id: Option<&str>,
    is_current: impl Fn() -> bool,
) -> Result<CameraSubscription, String> {
    let key = camera_key(camera_id);
    let mut guard = lock_hub();
    if !is_current() {
        return Err("camera capture was cancelled".into());
    }
    if let Some(host) = guard.as_ref()
        && host.shared.key == key
        && let Some(subscription) = host.shared.subscribe()
    {
        trace(
            "subscribed_existing",
            &format!("sessions={}", active_sessions_locked(&guard)),
        );
        return Ok(subscription);
    }
    // A different camera, or a host that is shutting down: wait until the
    // device is released before opening another session.
    if let Some(mut previous) = guard.take() {
        {
            let mut state = previous.shared.state();
            state.stopping = true;
        }
        previous.shared.unpark();
        if let Some(thread) = previous.thread.take() {
            let _ = thread.join();
        }
    }
    if !is_current() {
        return Err("camera capture was cancelled".into());
    }

    let source = if key.is_empty() {
        VideoSourceId::DefaultCamera
    } else {
        VideoSourceId::Camera(key.clone())
    };
    let shared = Arc::new(HostShared {
        key,
        state: Mutex::new(HostState {
            subscribers: Vec::new(),
            stopping: false,
            failure: None,
        }),
        leases: AtomicUsize::new(0),
        wake: Mutex::new(None),
        alive: AtomicBool::new(true),
    });
    // Register the first consumer before the thread starts so no frame is lost.
    let subscription = shared
        .subscribe()
        .ok_or_else(|| "camera capture host unavailable".to_owned())?;
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let host_shared = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("superior-camera-host".into())
        .spawn(move || host_main(host_shared, source, ready_tx))
        .map_err(|error| error.to_string())?;
    match ready_rx.recv() {
        Ok(Ok(())) => {
            HOSTS_OPENED.fetch_add(1, Ordering::Relaxed);
            *guard = Some(HostHandle {
                shared,
                thread: Some(thread),
            });
            trace(
                "host_opened",
                &format!("sessions={} opened_total={}", 1, sessions_opened()),
            );
            Ok(subscription)
        }
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            let _ = thread.join();
            Err("camera capture host stopped while opening".to_owned())
        }
    }
}

fn active_sessions_locked(guard: &Option<HostHandle>) -> usize {
    usize::from(guard.as_ref().is_some_and(|host| {
        host.shared.alive.load(Ordering::Acquire)
            && host
                .shared
                .state
                .try_lock()
                .is_ok_and(|state| !state.stopping)
    }))
}

fn host_main(
    shared: Arc<HostShared>,
    source: VideoSourceId,
    ready: SyncSender<Result<(), String>>,
) {
    *shared
        .wake
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(thread::current());
    let started = NativeMediaEngine::for_host()
        .realtime_video_io()
        .start_capture(VideoCaptureRequest {
            source,
            frames_per_second: 30,
            queue_capacity: 2,
        });
    let mut session = match started {
        Ok(session) => {
            let _ = ready.send(Ok(()));
            session
        }
        Err(error) => {
            shared.alive.store(false, Ordering::Release);
            shared.state().subscribers.clear();
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };

    let mut queue_report_at = Instant::now();
    let blur_trace =
        cfg!(debug_assertions) && std::env::var("SUPERIOR_BLUR_TRACE").as_deref() == Ok("1");
    let trace_queues = crate::startup_trace::meeting_enabled() || blur_trace;
    let mut captured = 0_u64;
    #[cfg(target_os = "linux")]
    let capture_started_at = Instant::now();
    #[cfg(target_os = "linux")]
    let mut last_frame_at: Option<Instant> = None;
    let failure = loop {
        let consumers = {
            let mut state = shared.state();
            if state.stopping
                || (state.subscribers.is_empty() && shared.leases.load(Ordering::Acquire) == 0)
            {
                state.stopping = true;
                break None;
            }
            state.subscribers.len()
        };
        match session.try_next_frame() {
            Ok(Some(frame)) => {
                #[cfg(target_os = "linux")]
                {
                    last_frame_at = Some(Instant::now());
                }
                if blur_trace {
                    captured += 1;
                }
                if consumers > 0 {
                    fan_out(&shared, frame);
                }
            }
            Ok(None) => {
                #[cfg(target_os = "linux")]
                {
                    let (since, timeout) = last_frame_at
                        .map_or((capture_started_at, FIRST_FRAME_TIMEOUT), |last_frame| {
                            (last_frame, FRAME_STALL_TIMEOUT)
                        });
                    let gap = since.elapsed();
                    if gap >= timeout {
                        trace(
                            "frame_timeout",
                            &format!("frame_gap_ms={}", gap.as_millis()),
                        );
                        break Some(format!(
                            "camera capture timed out after {} ms without a frame",
                            gap.as_millis()
                        ));
                    }
                }
                thread::park_timeout(if consumers > 0 {
                    ACTIVE_POLL
                } else {
                    IDLE_DRAIN
                });
            }
            Err(error) => {
                break Some(error.to_string());
            }
        }
        if trace_queues && queue_report_at.elapsed() >= Duration::from_secs(5) {
            let state = shared.state();
            let queues = state
                .subscribers
                .iter()
                .map(|(id, queue)| {
                    let metrics = queue.metrics();
                    format!(
                        "subscriber={id}:queued={}:capacity={}:accepted={}:dropped_oldest={}",
                        metrics.queued, metrics.capacity, metrics.accepted, metrics.dropped_oldest,
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            drop(state);
            if blur_trace {
                eprintln!(
                    "blur camera_fps={:.2} {queues}",
                    captured as f64 / queue_report_at.elapsed().as_secs_f64()
                );
                captured = 0;
            }
            trace("queue_window", &queues);
            queue_report_at = Instant::now();
        }
    };

    // End the subscription before waiting on native teardown. Reopening waits
    // for this host thread to finish, and queued native frames must release
    // their buffers before the driver can finish closing the device.
    let subscribers = {
        let mut state = shared.state();
        state.stopping = true;
        state.failure = failure;
        std::mem::take(&mut state.subscribers)
    };
    for (_, queue) in subscribers {
        while queue.try_pop().is_some() {}
    }
    shared.alive.store(false, Ordering::Release);
    let stopped = session.stop();
    drop(session);
    match stopped {
        Ok(()) => trace("host_stopped", "outcome=ok"),
        Err(error) => {
            trace(
                "host_stopped",
                &format!(
                    "outcome=error detail_hash={}",
                    crate::startup_trace::short_hash(&error.to_string())
                ),
            );
        }
    }
}

fn fan_out(shared: &HostShared, frame: VideoFrame) {
    let state = shared.state();
    for (_, queue) in &state.subscribers {
        let replaced = queue.push_latest(frame.clone());
        drop(replaced);
    }
}
