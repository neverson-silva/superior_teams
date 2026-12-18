//! Development-only process and tracing instrumentation.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    future::Future,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tracing_subscriber::{fmt::format::FmtSpan, layer::SubscriberExt, prelude::*};

// This direct dependency activates the instrumented version of GPUI's patched renderer.
#[allow(unused_imports)]
use gpui_renderer_wgpu as _;

static STARTED_AT: OnceLock<Instant> = OnceLock::new();
static STOP_SAMPLER: AtomicBool = AtomicBool::new(false);
static SAMPLER_THREAD: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
static PROCESS_CPU_BITS: AtomicU32 = AtomicU32::new(0);
static PROCESS_RSS_BYTES: AtomicU64 = AtomicU64::new(0);
static PROCESS_VIRTUAL_BYTES: AtomicU64 = AtomicU64::new(0);
static PROCESS_THREAD_COUNT: AtomicU64 = AtomicU64::new(u64::MAX);
static SYSTEM_USED_BYTES: AtomicU64 = AtomicU64::new(0);
static SYSTEM_TOTAL_BYTES: AtomicU64 = AtomicU64::new(0);
static PROFILING_REQUESTED: OnceLock<bool> = OnceLock::new();
static PROFILE_LOG: OnceLock<ProfileLog> = OnceLock::new();
static SESSION_ID: OnceLock<String> = OnceLock::new();

const PROFILE_LOG_MAX_BYTES: u64 = 32 * 1024 * 1024;
const PROFILE_LOG_BACKUPS: usize = 5;

#[derive(Clone)]
struct ProfileLog {
    state: Arc<Mutex<ProfileLogState>>,
}

struct ProfileLogState {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    bytes: u64,
}

struct ProfileLogGuard<'a> {
    state: MutexGuard<'a, ProfileLogState>,
}

impl ProfileLog {
    fn open() -> io::Result<(Self, PathBuf)> {
        let path = profile_log_path();
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let bytes = file.metadata()?.len();
        let file = BufWriter::with_capacity(64 * 1024, file);
        Ok((
            Self {
                state: Arc::new(Mutex::new(ProfileLogState {
                    path: path.clone(),
                    file: Some(file),
                    bytes,
                })),
            },
            path,
        ))
    }

    fn flush(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(file) = state.file.as_mut() {
            let _ = file.flush();
        }
    }
}

impl ProfileLogState {
    fn rotate_if_full(&mut self) {
        if self.bytes < PROFILE_LOG_MAX_BYTES {
            return;
        }

        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        for index in (1..=PROFILE_LOG_BACKUPS).rev() {
            let source = if index == 1 {
                self.path.clone()
            } else {
                rotated_path(&self.path, index - 1)
            };
            let destination = rotated_path(&self.path, index);
            if source.exists() {
                let _ = fs::remove_file(&destination);
                let _ = fs::rename(source, destination);
            }
        }

        match OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            Ok(file) => {
                self.file = Some(BufWriter::with_capacity(64 * 1024, file));
                self.bytes = 0;
            }
            Err(_) => {
                self.file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.path)
                    .ok()
                    .map(|file| BufWriter::with_capacity(64 * 1024, file));
                self.bytes = self
                    .file
                    .as_ref()
                    .and_then(|file| file.get_ref().metadata().ok())
                    .map_or(0, |metadata| metadata.len());
            }
        }
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for ProfileLog {
    type Writer = ProfileLogGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.rotate_if_full();
        ProfileLogGuard { state }
    }
}

impl Write for ProfileLogGuard<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let file = self
            .state
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("profile log is unavailable"))?;
        let written = file.write(buffer)?;
        self.state.bytes = self.state.bytes.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.state.file.as_mut().map_or(Ok(()), Write::flush)
    }
}

fn rotated_path(path: &Path, index: usize) -> PathBuf {
    let mut name: OsString = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{index}"));
    path.with_file_name(name)
}

fn profile_log_path() -> PathBuf {
    if let Some(path) = std::env::var_os("SUPERIOR_TEAMS_PROFILE_LOG") {
        return PathBuf::from(path);
    }
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    std::env::temp_dir().join(format!(
        "superior-teams-profile-{}-{epoch_ms}.jsonl",
        std::process::id()
    ))
}

fn process_sample_interval() -> Duration {
    let millis = std::env::var("SUPERIOR_TEAMS_PROFILE_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(|value| value.clamp(100, 10_000))
        .unwrap_or(250);
    Duration::from_millis(millis)
}

pub(crate) fn profiling_requested() -> bool {
    *PROFILING_REQUESTED
        .get_or_init(|| !std::env::var("SUPERIOR_TEAMS_PROFILING").is_ok_and(|value| value == "0"))
}

pub(crate) fn session_id() -> &'static str {
    SESSION_ID
        .get_or_init(|| uuid::Uuid::new_v4().to_string())
        .as_str()
}

/// Enters a synchronous render scope only in the explicit diagnostic build.
pub(crate) fn profile_scope(component: &'static str) -> Option<tracing::span::EnteredSpan> {
    profiling_requested().then(|| {
        tracing::info_span!(
            target: "superior_teams::ui",
            "ui_scope",
            scope = component
        )
        .entered()
    })
}

pub(crate) fn start() {
    if !profiling_requested() {
        return;
    }

    STARTED_AT.get_or_init(Instant::now);
    match ProfileLog::open() {
        Ok((log, path)) => {
            let _ = PROFILE_LOG.set(log);
            eprintln!("[PROFILE] structured diagnostics: {}", path.display());
        }
        Err(error) => eprintln!("[PROFILE] could not open local diagnostics file: {error}"),
    }
    install_tracing();
    start_process_sampler();
    tracing::info!(
        target: "superior_teams::profiling",
        event = "session_started",
        run_id = session_id(),
        package_version = env!("CARGO_PKG_VERSION"),
        build_profile = "dev",
        debug_assertions = cfg!(debug_assertions),
        profiling_mode = if cfg!(feature = "dev-profiling-full") {
            "full"
        } else {
            "standard"
        },
        allocation_capture = cfg!(feature = "dev-profiling-allocations"),
        tokio_capture = cfg!(feature = "dev-profiling-tokio"),
        target_os = std::env::consts::OS,
        target_arch = std::env::consts::ARCH,
        sample_interval_ms = process_sample_interval().as_millis() as u64,
        span_events = profile_span_events_enabled(),
        log_rotation_bytes = PROFILE_LOG_MAX_BYTES,
        log_rotation_files = PROFILE_LOG_BACKUPS,
        "development diagnostics session started"
    );
}

pub(crate) fn stop() {
    STOP_SAMPLER.store(true, Ordering::Release);
    if let Some(handle) = SAMPLER_THREAD
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
    {
        handle.thread().unpark();
        let _ = handle.join();
    }
    if profiling_requested() {
        tracing::info!(target: "superior_teams::profiling", event = "session_stopped", "development diagnostics session stopped");
        if let Some(log) = PROFILE_LOG.get() {
            log.flush();
        }
    }
}

pub(crate) fn event(name: &str, generation: u64, operation: &str) {
    event_with_details(name, generation, operation, "");
}

pub(crate) fn event_with_details(name: &str, generation: u64, operation: &str, details: &str) {
    if !profiling_requested() {
        return;
    }
    tracing::info!(
        target: "superior_teams::lifecycle",
        event = name,
        run_id = session_id(),
        generation,
        operation,
        details,
        elapsed_us = STARTED_AT
            .get()
            .map_or(0, |started| started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64),
        "application lifecycle event"
    );
}

pub(crate) fn in_span<F: Future>(name: &'static str, future: F) -> impl Future<Output = F::Output> {
    use tracing::Instrument as _;
    future.instrument(tracing::info_span!(
        target: "superior_teams::task",
        "lifecycle_task",
        task = name
    ))
}

pub(crate) fn process_metric_fields() -> String {
    if !profiling_requested() {
        return String::new();
    }
    let threads = PROCESS_THREAD_COUNT.load(Ordering::Relaxed);
    format!(
        "process_cpu_pct={:.2} rss_bytes={} virtual_bytes={} process_threads={} system_used_bytes={} system_total_bytes={}",
        f32::from_bits(PROCESS_CPU_BITS.load(Ordering::Relaxed)),
        PROCESS_RSS_BYTES.load(Ordering::Relaxed),
        PROCESS_VIRTUAL_BYTES.load(Ordering::Relaxed),
        if threads == u64::MAX {
            "unavailable".to_owned()
        } else {
            threads.to_string()
        },
        SYSTEM_USED_BYTES.load(Ordering::Relaxed),
        SYSTEM_TOTAL_BYTES.load(Ordering::Relaxed),
    )
}

fn profile_span_events_enabled() -> bool {
    cfg!(feature = "dev-profiling-full")
        || std::env::var("SUPERIOR_TEAMS_PROFILE_SPANS").is_ok_and(|value| value == "1")
}

fn install_tracing() {
    let Some(profile_log) = PROFILE_LOG.get() else {
        eprintln!(
            "[PROFILE] local diagnostics file is unavailable; structured file logging disabled"
        );
        return;
    };

    // Full span lifecycle events are useful for targeted UI/task profiling,
    // but the render tree enters thousands of spans per second. Keep standard
    // profiling focused on explicit lifecycle and process events so the
    // profiler does not become a significant source of CPU and log churn.
    let span_events = if profile_span_events_enabled() {
        FmtSpan::FULL
    } else {
        FmtSpan::NONE
    };

    #[cfg(feature = "dev-profiling-tokio")]
    if std::env::var("SUPERIOR_TEAMS_TOKIO_CONSOLE").is_ok_and(|value| value == "1") {
        let console_layer = console_subscriber::ConsoleLayer::builder()
            .server_addr((std::net::Ipv4Addr::LOCALHOST, 6669))
            .spawn();
        let subscriber = tracing_subscriber::registry()
            .with(console_layer)
            .with(profile_file_layer::<_>(profile_log.clone(), span_events));
        if let Err(error) = tracing::subscriber::set_global_default(subscriber) {
            eprintln!("[PROFILE] could not install tracing subscriber: {error}");
        } else {
            eprintln!("[PROFILE] Tokio Console listening on 127.0.0.1:6669");
        }
        return;
    }

    let subscriber = tracing_subscriber::registry()
        .with(profile_file_layer::<_>(profile_log.clone(), span_events));
    if let Err(error) = tracing::subscriber::set_global_default(subscriber) {
        eprintln!("[PROFILE] could not install tracing subscriber: {error}");
    }
}

fn profile_file_layer<S>(
    profile_log: ProfileLog,
    span_events: FmtSpan,
) -> impl tracing_subscriber::Layer<S> + Send + Sync + 'static
where
    S: tracing::Subscriber + for<'span> tracing_subscriber::registry::LookupSpan<'span> + 'static,
{
    tracing_subscriber::fmt::layer()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_span_events(span_events)
        .with_thread_ids(true)
        .with_thread_names(true)
        .with_writer(profile_log)
        .with_filter(tracing_subscriber::filter::filter_fn(|metadata| {
            let target = metadata.target();
            target.starts_with("superior_teams")
                || target.starts_with("superior-teams")
                || target.starts_with("superiorteams")
                || target.starts_with("native_media")
                || target.starts_with("gpui")
                || target.starts_with("tokio::task")
        }))
}

fn start_process_sampler() {
    let Ok(sampler) = thread::Builder::new()
        .name("process-profile-sampler".into())
        .spawn(sample_process)
    else {
        eprintln!("[PROFILE] could not start process sampler");
        return;
    };

    let mut slot = SAMPLER_THREAD
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(sampler);
}

fn sample_process() {
    let pid = Pid::from(std::process::id() as usize);
    let interval = process_sample_interval();
    let Ok(mut system) = System::new() else {
        tracing::warn!(
            target: "superior_teams::process",
            event = "process_sampler_unavailable",
            run_id = session_id(),
            reason = "sysinfo_initialization_failed",
            "process sampler unavailable"
        );
        return;
    };
    let pids = [pid];
    let refresh_kind = ProcessRefreshKind::nothing().with_memory().with_cpu();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, refresh_kind);

    while !STOP_SAMPLER.load(Ordering::Acquire) {
        thread::park_timeout(interval);
        if STOP_SAMPLER.load(Ordering::Acquire) {
            break;
        }

        system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, refresh_kind);
        system.refresh_memory();
        let Some(process) = system.process(pid) else {
            continue;
        };

        let cpu_pct = process.cpu_usage();
        let logical_cpu_count = system.cpus().len().max(1);
        let cpu_machine_pct = cpu_pct / logical_cpu_count as f32;
        let rss_bytes = process.memory();
        let virtual_bytes = process.virtual_memory();
        let thread_count = process.tasks().map_or(u64::MAX, |tasks| tasks.len() as u64);
        let system_used_bytes = system.used_memory();
        let system_total_bytes = system.total_memory();

        PROCESS_CPU_BITS.store(cpu_pct.to_bits(), Ordering::Relaxed);
        PROCESS_RSS_BYTES.store(rss_bytes, Ordering::Relaxed);
        PROCESS_VIRTUAL_BYTES.store(virtual_bytes, Ordering::Relaxed);
        PROCESS_THREAD_COUNT.store(thread_count, Ordering::Relaxed);
        SYSTEM_USED_BYTES.store(system_used_bytes, Ordering::Relaxed);
        SYSTEM_TOTAL_BYTES.store(system_total_bytes, Ordering::Relaxed);

        let elapsed_ms = STARTED_AT
            .get()
            .map_or(0, |started| started.elapsed().as_millis());
        let process_threads_available = thread_count != u64::MAX;
        let process_threads = if process_threads_available {
            thread_count
        } else {
            0
        };
        tracing::info!(
            target: "superior_teams::process",
            event = "process_sample",
            run_id = session_id(),
            elapsed_ms,
            cpu_pct,
            cpu_machine_pct,
            logical_cpu_count,
            rss_bytes,
            virtual_bytes,
            process_threads,
            process_threads_available,
            system_used_bytes,
            system_total_bytes,
            "process resource sample"
        );
        if let Some(log) = PROFILE_LOG.get() {
            log.flush();
        }
    }
}
