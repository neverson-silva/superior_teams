//! Bounded, asynchronous Chrome Trace output for the optional wgpu-profiler.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use wgpu_profiler::GpuTimerQueryResult;

const DEFAULT_MAX_FRAMES: usize = 18_000;
const FLUSH_INTERVAL: Duration = Duration::from_secs(2);

static GPU_TRACE_SENDER: OnceLock<Option<mpsc::SyncSender<Vec<GpuTimerQueryResult>>>> =
    OnceLock::new();

pub(crate) fn record_finished_frame(results: Vec<GpuTimerQueryResult>) {
    if results.is_empty() {
        return;
    }

    let Some(sender) = GPU_TRACE_SENDER.get_or_init(start_writer).as_ref() else {
        return;
    };
    if let Err(error) = sender.try_send(results) {
        match error {
            mpsc::TrySendError::Full(_) => {
                log::warn!("GPU profiling output queue is full; dropping a completed frame")
            }
            mpsc::TrySendError::Disconnected(_) => {
                log::warn!("GPU profiling output writer stopped")
            }
        }
    }
}

fn start_writer() -> Option<mpsc::SyncSender<Vec<GpuTimerQueryResult>>> {
    let (sender, receiver) = mpsc::sync_channel(256);
    let output_path = output_path();
    let max_frames = std::env::var("SUPERIOR_TEAMS_GPU_TRACE_MAX_FRAMES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_MAX_FRAMES);

    match thread::Builder::new()
        .name("gpu-profile-writer".into())
        .spawn(move || write_snapshots(receiver, output_path, max_frames))
    {
        Ok(_) => Some(sender),
        Err(error) => {
            log::warn!("could not start GPU profiling writer: {error}");
            None
        }
    }
}

fn output_path() -> PathBuf {
    std::env::var_os("SUPERIOR_TEAMS_GPU_TRACE_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from("target")
                .join("superior-teams-profiling")
                .join("gpu-trace.json")
        })
}

fn write_snapshots(
    receiver: mpsc::Receiver<Vec<GpuTimerQueryResult>>,
    output_path: PathBuf,
    max_frames: usize,
) {
    let mut frames = VecDeque::with_capacity(max_frames.min(DEFAULT_MAX_FRAMES));
    let mut last_flush = Instant::now();
    let mut has_new_data = false;

    loop {
        match receiver.recv_timeout(FLUSH_INTERVAL) {
            Ok(frame) => {
                has_new_data |= push_frame(&mut frames, frame, max_frames);
                while let Ok(frame) = receiver.try_recv() {
                    has_new_data |= push_frame(&mut frames, frame, max_frames);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if has_new_data {
                    write_snapshot(&output_path, &frames);
                }
                return;
            }
        }

        if has_new_data && last_flush.elapsed() >= FLUSH_INTERVAL {
            write_snapshot(&output_path, &frames);
            has_new_data = false;
            last_flush = Instant::now();
        }
    }
}

fn push_frame(
    frames: &mut VecDeque<Vec<GpuTimerQueryResult>>,
    frame: Vec<GpuTimerQueryResult>,
    max_frames: usize,
) -> bool {
    let frame = frame
        .into_iter()
        .filter(|query| query.time.is_some() || !query.nested_queries.is_empty())
        .collect::<Vec<_>>();
    if frame.is_empty() {
        return false;
    }

    frames.push_back(frame);
    while frames.len() > max_frames {
        frames.pop_front();
    }
    true
}

fn write_snapshot(output_path: &PathBuf, frames: &VecDeque<Vec<GpuTimerQueryResult>>) {
    if let Some(parent) = output_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        if let Err(error) = std::fs::create_dir_all(parent) {
            log::warn!(
                "could not create GPU trace directory {}: {error}",
                parent.display()
            );
            return;
        }
    }

    let results = frames.iter().flatten().cloned().collect::<Vec<_>>();
    if let Err(error) = wgpu_profiler::chrometrace::write_chrometrace(output_path, &results) {
        log::warn!(
            "could not write GPU trace {}: {error}",
            output_path.display()
        );
    }
}
