//! Local file playback integration for message attachment previews.
//!
//! Container demux and playback workers are app integration details. Audio
//! decoding/output and video decoding are delegated to native-media-engine.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::infrastructure::local::media_devices::i420_to_bgra_fast;
use superiorteams_media_engine::{
    AacAudioDecoderConfig, AudioFormat, AudioPlaybackBufferPort, BufferedAudioPlaybackSessionPort,
    ManagedMediaSession, ManagedMediaSessionPort, NativeMediaEngine, StreamingAudioConverter,
    StreamingAudioDecoder, StreamingPacketAudioDecoder,
};

#[derive(Debug)]
pub(crate) struct DecodedVideoFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
    pub(crate) timestamp_ms: u64,
}

pub(crate) struct AudioPlayback {
    position_frames: Arc<AtomicU64>,
    seek_epoch: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    commands: mpsc::Sender<AudioPlaybackCommand>,
    worker: Option<thread::JoinHandle<()>>,
    duration_ms: u64,
    sample_rate: u32,
}

enum AudioPlaybackCommand {
    SetPlaying(bool),
    Seek(u64, u64),
    Stop,
}

impl AudioPlayback {
    pub(crate) fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Acquire) && !self.finished.load(Ordering::Acquire)
    }

    pub(crate) fn position_ms(&self) -> u64 {
        let frames = self.position_frames.load(Ordering::Acquire);
        (frames as u128 * 1_000 / u128::from(self.sample_rate.max(1))) as u64
    }

    pub(crate) fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub(crate) fn set_playing(&self, playing: bool) {
        if playing && self.finished.load(Ordering::Acquire) {
            self.seek_ms(0);
        }
        self.playing.store(playing, Ordering::Release);
        let _ = self
            .commands
            .send(AudioPlaybackCommand::SetPlaying(playing));
    }

    pub(crate) fn seek_ms(&self, position_ms: u64) {
        let clamped_ms = if self.duration_ms > 0 {
            position_ms.min(self.duration_ms)
        } else {
            position_ms
        };
        let frames = (u128::from(clamped_ms) * u128::from(self.sample_rate) / 1_000) as u64;
        let epoch = self.seek_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.position_frames.store(frames, Ordering::Release);
        self.finished.store(
            self.duration_ms > 0 && clamped_ms >= self.duration_ms,
            Ordering::Release,
        );
        let _ = self
            .commands
            .send(AudioPlaybackCommand::Seek(clamped_ms, epoch));
    }
}

impl Drop for AudioPlayback {
    fn drop(&mut self) {
        let _ = self.commands.send(AudioPlaybackCommand::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

const MAX_VIDEO_PREFETCH_FRAMES: usize = 3;
const MAX_VIDEO_PREFETCH_BYTES: usize = 48 * 1024 * 1024;
const VIDEO_DECODER_QUEUE_CAPACITY: usize = 2;
const AUDIO_STREAM_INPUT_FRAMES: usize = 2_048;
const AUDIO_OUTPUT_CHUNK_FRAMES: usize = 960;

fn video_prefetch_capacity(frame_bytes: usize) -> usize {
    (MAX_VIDEO_PREFETCH_BYTES / frame_bytes.max(1)).clamp(1, MAX_VIDEO_PREFETCH_FRAMES)
}

pub(crate) struct VideoStartup {
    pub(crate) player: VideoPlayback,
    pub(crate) initial_frame: DecodedVideoFrame,
    pub(crate) duration_ms: u64,
    pub(crate) audio: Option<AudioPlayback>,
    pub(crate) audio_error: Option<String>,
}

struct VideoPrefetchState {
    frames: VecDeque<DecodedVideoFrame>,
    prefetch_capacity: usize,
    pending_seek_ms: Option<u64>,
    epoch: u64,
    seek_in_progress: bool,
    just_seeked: bool,
    eof: bool,
    stopped: bool,
    error: Option<String>,
}

struct VideoShared {
    state: Mutex<VideoPrefetchState>,
    wake: Condvar,
}

impl VideoShared {
    fn is_interrupted(&self, local_epoch: u64) -> bool {
        let state = self.state.lock().expect("video prefetch mutex poisoned");
        state.stopped || state.epoch != local_epoch || state.pending_seek_ms.is_some()
    }
}

pub(crate) struct VideoPlayback {
    shared: Arc<VideoShared>,
    worker: Option<thread::JoinHandle<()>>,
}

impl VideoPlayback {
    pub(crate) fn wait_for_seek_frame_task(
        &self,
        target_epoch: u64,
    ) -> impl FnOnce() -> Option<DecodedVideoFrame> + Send + 'static {
        let shared = Arc::clone(&self.shared);
        move || wait_for_seek_frame(&shared, target_epoch)
    }

    pub(crate) fn seek_ms(&self, position_ms: u64) -> u64 {
        let mut state = self
            .shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned");
        state.epoch = state.epoch.wrapping_add(1);
        state.pending_seek_ms = Some(position_ms);
        state.frames.clear();
        state.seek_in_progress = true;
        state.just_seeked = false;
        state.eof = false;
        state.error = None;
        let epoch = state.epoch;
        self.shared.wake.notify_all();
        epoch
    }

    pub(crate) fn advance_to(&self, position_ms: u64) -> Option<DecodedVideoFrame> {
        let mut state = self
            .shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned");
        if state.seek_in_progress {
            return None;
        }
        if state.just_seeked {
            if let Some(frame) = state.frames.pop_front() {
                state.just_seeked = false;
                self.shared.wake.notify_all();
                return Some(frame);
            }
            state.just_seeked = false;
        }
        let mut selected = None;
        while state
            .frames
            .front()
            .is_some_and(|frame| frame.timestamp_ms <= position_ms)
        {
            selected = state.frames.pop_front();
        }
        if selected.is_some() {
            self.shared.wake.notify_all();
        }
        selected
    }

    pub(crate) fn is_eof(&self) -> bool {
        self.shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned")
            .eof
    }

    pub(crate) fn has_queued_frames(&self) -> bool {
        !self
            .shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned")
            .frames
            .is_empty()
    }

    pub(crate) fn take_error(&self) -> Option<String> {
        self.shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned")
            .error
            .take()
    }

    pub(crate) fn stop(&mut self) {
        {
            let mut state = self
                .shared
                .state
                .lock()
                .expect("video prefetch mutex poisoned");
            state.stopped = true;
            state.frames.clear();
            self.shared.wake.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for VideoPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait_for_seek_frame(shared: &VideoShared, target_epoch: u64) -> Option<DecodedVideoFrame> {
    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
    while !state.stopped
        && state.epoch == target_epoch
        && state.seek_in_progress
        && state.error.is_none()
    {
        state = shared
            .wake
            .wait(state)
            .expect("video prefetch mutex poisoned");
    }
    if state.stopped || state.epoch != target_epoch {
        return None;
    }
    if state.just_seeked {
        if let Some(frame) = state.frames.pop_front() {
            state.just_seeked = false;
            shared.wake.notify_all();
            return Some(frame);
        }
        state.just_seeked = false;
    }
    None
}

struct Mp4VideoMetadata {
    video_track_id: u32,
    video_timescale: u32,
    video_sample_count: u32,
    duration_ms: u64,
    stream_config: Arc<superiorteams_media_engine::core::codec::EncodedVideoStreamConfig>,
    audio_track_id: Option<u32>,
}

fn open_mp4_reader(
    path: &PathBuf,
) -> Result<mp4::Mp4Reader<std::io::BufReader<std::fs::File>>, String> {
    use std::io::BufReader;

    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let file_size = file
        .metadata()
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?
        .len();
    mp4::Mp4Reader::read_header(BufReader::new(file), file_size)
        .map_err(|error| format!("Could not demux MP4 video: {error}"))
}

fn inspect_mp4_video(
    path: &PathBuf,
) -> Result<
    (
        mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
        Mp4VideoMetadata,
    ),
    String,
> {
    let mp4 = open_mp4_reader(path)?;
    let (video_track_id, video_timescale, video_duration_ticks, stts_ticks, avc_config) = {
        let video_track = mp4
            .tracks()
            .values()
            .find(|track| track.media_type().ok() == Some(mp4::MediaType::H264))
            .ok_or_else(|| "Video preview currently supports H.264 MP4 attachments".to_owned())?;
        let avc_config = video_track
            .trak
            .mdia
            .minf
            .stbl
            .stsd
            .avc1
            .as_ref()
            .ok_or_else(|| "The MP4 video track has no AVC decoder configuration".to_owned())?
            .avcc
            .clone();
        (
            video_track.track_id(),
            video_track.timescale(),
            video_track.trak.mdia.mdhd.duration,
            mp4_track_stts_duration_ticks(video_track),
            avc_config,
        )
    };
    if video_timescale == 0 {
        return Err("The H.264 MP4 track has an invalid time scale".to_owned());
    }
    let duration_ms = (u128::from(video_duration_ticks.max(stts_ticks)) * 1_000
        / u128::from(video_timescale)) as u64;
    let video_sample_count = mp4
        .sample_count(video_track_id)
        .map_err(|error| format!("Could not inspect MP4 samples: {error}"))?;
    let nal_length_size = usize::from(avc_config.length_size_minus_one & 0x03) + 1;
    let mut parameter_sets = avc_config
        .sequence_parameter_sets
        .iter()
        .map(|unit| unit.bytes.clone())
        .collect::<Vec<_>>();
    parameter_sets.extend(
        avc_config
            .picture_parameter_sets
            .iter()
            .map(|unit| unit.bytes.clone())
            .collect::<Vec<_>>(),
    );
    if !parameter_sets
        .iter()
        .any(|unit| unit.first().is_some_and(|header| header & 0x1f == 7))
        || !parameter_sets
            .iter()
            .any(|unit| unit.first().is_some_and(|header| header & 0x1f == 8))
    {
        return Err("The H.264 MP4 track is missing SPS/PPS configuration".to_owned());
    }

    let stream_config =
        superiorteams_media_engine::core::codec::EncodedVideoStreamConfig::from_h264_parameter_sets(
            nal_length_size as u8,
            parameter_sets,
        )
        .map(Arc::new)
        .map_err(|error| format!("Could not configure the native H.264 decoder: {error}"))?;

    let audio_track_id = mp4
        .tracks()
        .values()
        .find(|track| track.media_type().ok() == Some(mp4::MediaType::AAC))
        .map(|track| track.track_id());

    let metadata = Mp4VideoMetadata {
        video_track_id,
        video_timescale,
        video_sample_count,
        duration_ms,
        stream_config,
        audio_track_id,
    };
    Ok((mp4, metadata))
}

fn mp4_track_stts_duration_ticks(track: &mp4::Mp4Track) -> u64 {
    if !track.trafs.is_empty() {
        return u64::from(track.sample_count()) * u64::from(track.default_sample_duration);
    }
    track
        .trak
        .mdia
        .minf
        .stbl
        .stts
        .entries
        .iter()
        .fold(0_u64, |acc, entry| {
            acc.saturating_add(u64::from(entry.sample_count) * u64::from(entry.sample_delta))
        })
}

fn mp4_sample_id_for_ticks(track: &mp4::Mp4Track, target_ticks: u64) -> u32 {
    let sample_count = track.sample_count();
    if sample_count == 0 {
        return 1;
    }
    if !track.trafs.is_empty() {
        if track.default_sample_duration == 0 {
            return 1;
        }
        return ((target_ticks / u64::from(track.default_sample_duration)) + 1)
            .clamp(1, u64::from(sample_count)) as u32;
    }
    let mut sample_id = 1_u32;
    let mut elapsed = 0_u64;
    for entry in &track.trak.mdia.minf.stbl.stts.entries {
        let span = u64::from(entry.sample_count).saturating_mul(u64::from(entry.sample_delta));
        if target_ticks < elapsed.saturating_add(span) {
            let offset = if entry.sample_delta == 0 {
                0
            } else {
                (target_ticks - elapsed) / u64::from(entry.sample_delta)
            };
            return sample_id
                .saturating_add(u32::try_from(offset).unwrap_or(u32::MAX))
                .min(sample_count);
        }
        sample_id = sample_id.saturating_add(entry.sample_count);
        elapsed = elapsed.saturating_add(span);
    }
    sample_count
}

fn mp4_sync_sample_at_or_before(track: &mp4::Mp4Track, target_sample_id: u32) -> u32 {
    if !track.trafs.is_empty() {
        let trafs = track.trafs.len() as u32;
        let per_traf = (track.sample_count() / trafs.max(1)).max(1);
        let candidate = (target_sample_id / per_traf) * per_traf;
        return candidate.max(1).min(track.sample_count().max(1));
    }
    if let Some(stss) = &track.trak.mdia.minf.stbl.stss
        && !stss.entries.is_empty()
    {
        let idx = stss.entries.partition_point(|&id| id <= target_sample_id);
        return if idx == 0 {
            stss.entries[0]
        } else {
            stss.entries[idx - 1]
        };
    }
    target_sample_id.max(1)
}

fn convert_decoded_video_frame(
    video_io: &superiorteams_media_engine::VideoIoService<
        superiorteams_media_engine::NativePlatformAdapters,
    >,
    frame: &superiorteams_media_engine::core::frame::VideoFrame,
) -> Result<(DecodedVideoFrame, usize), String> {
    let timestamp_ms = frame.metadata().timestamp_ns / 1_000_000;
    let preview = video_io
        .copy_for_preview(frame)
        .map_err(|error| format!("Could not copy native video frame for preview: {error}"))?;
    let pixel_count =
        superiorteams_media_engine::video_preview_pixels(preview.width, preview.height)
            .ok_or_else(|| "Native video frame has invalid dimensions".to_owned())?;
    let expected_len = pixel_count
        .checked_mul(4)
        .ok_or_else(|| "Native video frame size overflowed".to_owned())?;
    let pixels = match preview.format {
        superiorteams_media_engine::VideoPreviewPixelFormat::Bgra8 => preview.pixels,
        superiorteams_media_engine::VideoPreviewPixelFormat::I420 => i420_to_bgra_fast(&preview)
            .ok_or_else(|| "Native video frame has an invalid I420 layout".to_owned())?,
    };
    if pixels.len() != expected_len {
        return Err("Native video frame has an invalid preview layout".to_owned());
    }
    let frame_bytes = pixels.len().max(1);
    Ok((
        DecodedVideoFrame {
            width: preview.width,
            height: preview.height,
            pixels,
            timestamp_ms,
        },
        frame_bytes,
    ))
}

fn decode_single_mp4_sample(
    sample_id: u32,
    sample: &mp4::Mp4Sample,
    video_timescale: u32,
    last_packet_timestamp_ns: &mut Option<u64>,
    decoder: &mut dyn superiorteams_media_engine::RealtimeVideoDecoder,
) -> Result<(), String> {
    let timestamp_ticks =
        (i128::from(sample.start_time) + i128::from(sample.rendering_offset)).max(0) as u128;
    let raw_timestamp_ns =
        u64::try_from(timestamp_ticks.saturating_mul(1_000_000_000) / u128::from(video_timescale))
            .unwrap_or(u64::MAX);
    let timestamp_ns = last_packet_timestamp_ns.map_or(raw_timestamp_ns, |previous| {
        raw_timestamp_ns.max(previous.saturating_add(1))
    });
    *last_packet_timestamp_ns = Some(timestamp_ns);
    let duration_ns = (u128::from(sample.duration) * 1_000_000_000 / u128::from(video_timescale))
        .max(1)
        .min(u128::from(u64::MAX)) as u64;
    let packet = superiorteams_media_engine::core::codec::EncodedVideoPacket::new(
        superiorteams_media_engine::core::codec::EncodedVideoPacketMetadata {
            sequence: u64::from(sample_id),
            timestamp_ns,
            duration_ns,
            keyframe: Some(sample.is_sync),
        },
        sample.bytes.to_vec(),
    )
    .map_err(|error| format!("Could not build native video packet: {error}"))?;
    decoder
        .decode(&packet)
        .map_err(|error| format!("Could not decode native H.264 frame: {error}"))
}

/// Open a local H.264 MP4 attachment for progressive playback. Decodes only
/// until the first preview frame is ready on the video worker, then continues
/// prefetching inside a bounded window with backpressure.
pub(crate) fn create_video_playback(
    path: PathBuf,
    cancelled: Arc<AtomicBool>,
) -> Result<VideoStartup, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Video preview cancelled".to_owned());
    }
    let (mp4, metadata) = inspect_mp4_video(&path)?;
    if cancelled.load(Ordering::Acquire) {
        return Err("Video preview cancelled".to_owned());
    }

    let (audio, audio_error) = match metadata.audio_track_id {
        Some(track_id) => {
            let audio_path = path.clone();
            let audio_cancel = cancelled.clone();
            match start_audio_playback_worker(
                move || Mp4AacAudioSource::open(&audio_path, track_id).map(|s| Box::new(s) as _),
                false,
                audio_cancel,
            ) {
                Ok(audio) => (Some(audio), None),
                Err(error) => (None, Some(error)),
            }
        }
        None => (None, None),
    };

    if cancelled.load(Ordering::Acquire) {
        return Err("Video preview cancelled".to_owned());
    }

    let duration_ms = metadata.duration_ms;
    let shared = Arc::new(VideoShared {
        state: Mutex::new(VideoPrefetchState {
            frames: VecDeque::new(),
            prefetch_capacity: MAX_VIDEO_PREFETCH_FRAMES,
            pending_seek_ms: None,
            epoch: 0,
            seek_in_progress: false,
            just_seeked: false,
            eof: false,
            stopped: false,
            error: None,
        }),
        wake: Condvar::new(),
    });
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<DecodedVideoFrame, String>>(1);
    let worker_shared = Arc::clone(&shared);
    let worker_cancelled = Arc::clone(&cancelled);
    let worker = thread::Builder::new()
        .name("superior-attachment-video".into())
        .spawn(move || {
            run_attachment_video_worker_startup(
                mp4,
                metadata,
                worker_shared,
                worker_cancelled,
                ready_tx,
            );
        })
        .map_err(|error| format!("Could not start native video worker: {error}"))?;

    let deadline = Instant::now() + Duration::from_secs(10);
    let initial_frame = loop {
        if cancelled.load(Ordering::Acquire) {
            let mut player = VideoPlayback {
                shared,
                worker: Some(worker),
            };
            player.stop();
            return Err("Video preview cancelled".to_owned());
        }
        match ready_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(frame)) => break frame,
            Ok(Err(error)) => {
                let mut player = VideoPlayback {
                    shared,
                    worker: Some(worker),
                };
                player.stop();
                return Err(error);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() >= deadline {
                    let mut player = VideoPlayback {
                        shared,
                        worker: Some(worker),
                    };
                    player.stop();
                    return Err("Native video decoder did not produce an initial frame".to_owned());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut player = VideoPlayback {
                    shared,
                    worker: Some(worker),
                };
                player.stop();
                return Err("Native video worker exited before producing a frame".to_owned());
            }
        }
    };

    Ok(VideoStartup {
        player: VideoPlayback {
            shared,
            worker: Some(worker),
        },
        duration_ms: duration_ms.max(initial_frame.timestamp_ms),
        initial_frame,
        audio,
        audio_error,
    })
}

fn run_attachment_video_worker_startup(
    mut mp4: mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    metadata: Mp4VideoMetadata,
    shared: Arc<VideoShared>,
    cancelled: Arc<AtomicBool>,
    ready_tx: mpsc::SyncSender<Result<DecodedVideoFrame, String>>,
) {
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut decoder = match video_io.open_decoder(
        metadata.stream_config.clone(),
        superiorteams_media_engine::core::codec::HardwareAccelerationPolicy::PreferHardware,
        VIDEO_DECODER_QUEUE_CAPACITY,
    ) {
        Ok(decoder) => decoder,
        Err(error) => {
            let _ = ready_tx.send(Err(format!(
                "Could not initialize native H.264 decoder: {error}"
            )));
            return;
        }
    };

    let mut last_packet_timestamp_ns: Option<u64> = None;
    let mut next_sample_id = 1_u32;
    let mut initial_frame: Option<(DecodedVideoFrame, usize)> = None;
    let mut prefetch_capacity: Option<usize> = None;
    let mut overflow_frames: Vec<DecodedVideoFrame> = Vec::new();

    while next_sample_id <= metadata.video_sample_count {
        if cancelled.load(Ordering::Acquire) || shared.is_interrupted(0) {
            let _ = decoder.finish();
            let _ = ready_tx.send(Err("Video preview cancelled".to_owned()));
            return;
        }
        let sample_id = next_sample_id;
        next_sample_id += 1;
        let sample = match mp4.read_sample(metadata.video_track_id, sample_id) {
            Ok(Some(sample)) => sample,
            Ok(None) => continue,
            Err(error) => {
                let _ = decoder.finish();
                let _ = ready_tx.send(Err(format!("Could not read MP4 video sample: {error}")));
                return;
            }
        };
        if let Err(error) = decode_single_mp4_sample(
            sample_id,
            &sample,
            metadata.video_timescale,
            &mut last_packet_timestamp_ns,
            decoder.as_mut(),
        ) {
            let _ = decoder.finish();
            let _ = ready_tx.send(Err(error));
            return;
        }
        while let Some(native_frame) = decoder.try_next_frame() {
            if let Some(capacity) = prefetch_capacity
                && overflow_frames.len() >= capacity
            {
                continue;
            }
            match convert_decoded_video_frame(&video_io, &native_frame) {
                Ok((converted, bytes)) => {
                    if initial_frame.is_none() {
                        prefetch_capacity = Some(video_prefetch_capacity(bytes));
                        initial_frame = Some((converted, bytes));
                    } else {
                        overflow_frames.push(converted);
                    }
                }
                Err(error) => {
                    let _ = decoder.finish();
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            }
        }
        if initial_frame.is_some() {
            break;
        }
    }

    if initial_frame.is_none() {
        if let Err(error) = decoder.finish() {
            let _ = ready_tx.send(Err(format!(
                "Could not finish native H.264 decoding: {error}"
            )));
            return;
        }
        while let Some(native_frame) = decoder.try_next_frame() {
            if let Some(capacity) = prefetch_capacity
                && overflow_frames.len() >= capacity
            {
                continue;
            }
            match convert_decoded_video_frame(&video_io, &native_frame) {
                Ok((converted, bytes)) => {
                    if initial_frame.is_none() {
                        prefetch_capacity = Some(video_prefetch_capacity(bytes));
                        initial_frame = Some((converted, bytes));
                    } else {
                        overflow_frames.push(converted);
                    }
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            }
        }
    }

    let Some((initial_frame, frame_bytes)) = initial_frame else {
        let _ = ready_tx.send(Err(
            "The MP4 file contained no decodable H.264 frames".to_owned()
        ));
        return;
    };

    let prefetch_capacity =
        prefetch_capacity.unwrap_or_else(|| video_prefetch_capacity(frame_bytes));
    {
        let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
        if state.stopped || cancelled.load(Ordering::Acquire) {
            let _ = decoder.finish();
            let _ = ready_tx.send(Err("Video preview cancelled".to_owned()));
            return;
        }
        state.prefetch_capacity = prefetch_capacity;
        for frame in overflow_frames.into_iter().take(prefetch_capacity) {
            state.frames.push_back(frame);
        }
        state.eof = next_sample_id > metadata.video_sample_count;
    }

    if ready_tx.send(Ok(initial_frame)).is_err() {
        let _ = decoder.finish();
        return;
    }

    run_attachment_video_worker(
        mp4,
        metadata,
        decoder,
        next_sample_id,
        last_packet_timestamp_ns,
        shared,
    );
}

fn push_video_frame_with_backpressure(
    shared: &VideoShared,
    local_epoch: u64,
    frame: DecodedVideoFrame,
    mark_seek_complete: bool,
) -> bool {
    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
    loop {
        if state.stopped || state.epoch != local_epoch || state.pending_seek_ms.is_some() {
            return false;
        }
        if state.frames.len() < state.prefetch_capacity {
            state.frames.push_back(frame);
            if mark_seek_complete {
                state.seek_in_progress = false;
                state.just_seeked = true;
            }
            shared.wake.notify_all();
            return true;
        }
        state = shared
            .wake
            .wait(state)
            .expect("video prefetch mutex poisoned");
    }
}

fn run_attachment_video_worker(
    mut mp4: mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    metadata: Mp4VideoMetadata,
    mut decoder: Box<dyn superiorteams_media_engine::RealtimeVideoDecoder>,
    mut next_sample_id: u32,
    mut last_packet_timestamp_ns: Option<u64>,
    shared: Arc<VideoShared>,
) {
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut local_epoch = 0_u64;
    let mut seeking_target_ms: Option<u64> = None;
    let mut last_preroll: Option<DecodedVideoFrame> = None;

    loop {
        let seek_request = {
            let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
            loop {
                if state.stopped {
                    let _ = decoder.finish();
                    return;
                }
                if let Some(target_ms) = state.pending_seek_ms.take() {
                    local_epoch = state.epoch;
                    break Some(target_ms);
                }
                if !state.eof && state.frames.len() < state.prefetch_capacity {
                    break None;
                }
                state = shared
                    .wake
                    .wait(state)
                    .expect("video prefetch mutex poisoned");
            }
        };

        if let Some(target_ms) = seek_request {
            let _ = decoder.finish();
            last_preroll = None;
            seeking_target_ms = Some(target_ms);
            last_packet_timestamp_ns = None;
            decoder = match video_io.open_decoder(
                metadata.stream_config.clone(),
                superiorteams_media_engine::core::codec::HardwareAccelerationPolicy::PreferHardware,
                VIDEO_DECODER_QUEUE_CAPACITY,
            ) {
                Ok(new_decoder) => new_decoder,
                Err(error) => {
                    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                    if state.epoch == local_epoch && !state.stopped {
                        state.seek_in_progress = false;
                        state.error =
                            Some(format!("Could not reopen native H.264 decoder: {error}"));
                        shared.wake.notify_all();
                    }
                    continue;
                }
            };
            let target_ticks =
                (u128::from(target_ms) * u128::from(metadata.video_timescale) / 1_000) as u64;
            next_sample_id = mp4
                .tracks()
                .get(&metadata.video_track_id)
                .map(|track| {
                    let target_sample = mp4_sample_id_for_ticks(track, target_ticks);
                    mp4_sync_sample_at_or_before(track, target_sample)
                })
                .unwrap_or(1);
        }

        if next_sample_id > metadata.video_sample_count {
            if let Err(error) = decoder.finish() {
                let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                if state.epoch == local_epoch && !state.stopped {
                    state.seek_in_progress = false;
                    state.error = Some(format!("Could not finish native H.264 decoding: {error}"));
                    shared.wake.notify_all();
                }
                continue;
            }
            while let Some(native_frame) = decoder.try_next_frame() {
                if shared.is_interrupted(local_epoch) {
                    break;
                }
                match convert_decoded_video_frame(&video_io, &native_frame) {
                    Ok((frame, _)) => {
                        if let Some(target_ms) = seeking_target_ms {
                            if frame.timestamp_ms < target_ms {
                                last_preroll = Some(frame);
                            } else {
                                if frame.timestamp_ms > target_ms
                                    && let Some(preroll) = last_preroll.take()
                                    && !push_video_frame_with_backpressure(
                                        &shared,
                                        local_epoch,
                                        preroll,
                                        true,
                                    )
                                {
                                    break;
                                }
                                let mark = seeking_target_ms.take().is_some();
                                let _ = last_preroll.take();
                                if !push_video_frame_with_backpressure(
                                    &shared,
                                    local_epoch,
                                    frame,
                                    mark,
                                ) {
                                    break;
                                }
                            }
                        } else if !push_video_frame_with_backpressure(
                            &shared,
                            local_epoch,
                            frame,
                            false,
                        ) {
                            break;
                        }
                    }
                    Err(error) => {
                        let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                        if state.epoch == local_epoch && !state.stopped {
                            state.seek_in_progress = false;
                            state.error = Some(error);
                            shared.wake.notify_all();
                        }
                        break;
                    }
                }
            }
            if !shared.is_interrupted(local_epoch) {
                if seeking_target_ms.take().is_some()
                    && let Some(preroll) = last_preroll.take()
                {
                    let _ = push_video_frame_with_backpressure(&shared, local_epoch, preroll, true);
                }
                let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                if state.epoch == local_epoch && !state.stopped {
                    state.seek_in_progress = false;
                    state.eof = true;
                    shared.wake.notify_all();
                }
            }
            continue;
        }

        if shared.is_interrupted(local_epoch) {
            continue;
        }
        let sample_id = next_sample_id;
        next_sample_id += 1;
        let sample = match mp4.read_sample(metadata.video_track_id, sample_id) {
            Ok(Some(sample)) => sample,
            Ok(None) => continue,
            Err(error) => {
                let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                if state.epoch == local_epoch && !state.stopped {
                    state.seek_in_progress = false;
                    state.error = Some(format!("Could not read MP4 video sample: {error}"));
                    shared.wake.notify_all();
                }
                continue;
            }
        };
        if let Err(error) = decode_single_mp4_sample(
            sample_id,
            &sample,
            metadata.video_timescale,
            &mut last_packet_timestamp_ns,
            decoder.as_mut(),
        ) {
            let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
            if state.epoch == local_epoch && !state.stopped {
                state.seek_in_progress = false;
                state.error = Some(error);
                shared.wake.notify_all();
            }
            continue;
        }
        while let Some(native_frame) = decoder.try_next_frame() {
            if shared.is_interrupted(local_epoch) {
                break;
            }
            let (frame, _) = match convert_decoded_video_frame(&video_io, &native_frame) {
                Ok(converted) => converted,
                Err(error) => {
                    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                    if state.epoch == local_epoch && !state.stopped {
                        state.seek_in_progress = false;
                        state.error = Some(error);
                        shared.wake.notify_all();
                    }
                    break;
                }
            };
            if let Some(target_ms) = seeking_target_ms {
                if frame.timestamp_ms < target_ms {
                    last_preroll = Some(frame);
                    continue;
                }
                if frame.timestamp_ms > target_ms
                    && let Some(preroll) = last_preroll.take()
                {
                    if !push_video_frame_with_backpressure(&shared, local_epoch, preroll, true) {
                        break;
                    }
                    seeking_target_ms = None;
                    if !push_video_frame_with_backpressure(&shared, local_epoch, frame, false) {
                        break;
                    }
                    continue;
                }
                seeking_target_ms = None;
                last_preroll = None;
                if !push_video_frame_with_backpressure(&shared, local_epoch, frame, true) {
                    break;
                }
            } else if !push_video_frame_with_backpressure(&shared, local_epoch, frame, false) {
                break;
            }
        }
    }
}

struct Mp4AacAudioSource {
    mp4: mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    track_id: u32,
    timescale: u32,
    sample_count: u32,
    next_sample_id: u32,
    duration_ms: u64,
    decoder: Box<dyn StreamingPacketAudioDecoder>,
    staging: Vec<f32>,
    staging_offset: usize,
    pending_skip_frames: usize,
}

impl Mp4AacAudioSource {
    fn open(path: &PathBuf, track_id: u32) -> Result<Self, String> {
        let mp4 = open_mp4_reader(path)?;
        let (aac, sample_rate, timescale, mdhd_ticks, stts_ticks) = {
            let track = mp4
                .tracks()
                .get(&track_id)
                .ok_or_else(|| "The MP4 AAC track disappeared".to_owned())?;
            let aac = track
                .trak
                .mdia
                .minf
                .stbl
                .stsd
                .mp4a
                .as_ref()
                .and_then(|mp4a| mp4a.esds.as_ref())
                .map(|esds| esds.es_desc.dec_config.dec_specific.clone())
                .ok_or_else(|| "The MP4 AAC track has no decoder configuration".to_owned())?;
            let sample_rate = track
                .sample_freq_index()
                .map_err(|error| format!("Invalid AAC sample rate: {error}"))?
                .freq();
            (
                aac,
                sample_rate,
                track.timescale().max(1),
                track.trak.mdia.mdhd.duration,
                mp4_track_stts_duration_ticks(track),
            )
        };
        let sample_count = mp4
            .sample_count(track_id)
            .map_err(|error| format!("Could not inspect MP4 AAC samples: {error}"))?;
        let duration_ms =
            (u128::from(mdhd_ticks.max(stts_ticks)) * 1_000 / u128::from(timescale)) as u64;
        let config = AacAudioDecoderConfig {
            audio_object_type: aac.profile,
            sampling_frequency_index: aac.freq_index,
            channel_configuration: aac.chan_conf,
            sample_rate_hz: sample_rate,
        };
        let decoder = NativeMediaEngine::for_host()
            .audio_assets()
            .open_aac_packet_decoder(&config)?;

        let mut source = Self {
            mp4,
            track_id,
            timescale,
            sample_count,
            next_sample_id: 1,
            duration_ms,
            decoder,
            staging: Vec::new(),
            staging_offset: 0,
            pending_skip_frames: 0,
        };
        if !source.decode_next_sample_into_staging()? {
            return Err("MP4 AAC track contained no decodable samples".to_owned());
        }
        Ok(source)
    }

    fn decode_next_sample_into_staging(&mut self) -> Result<bool, String> {
        while self.next_sample_id <= self.sample_count {
            let sample_id = self.next_sample_id;
            self.next_sample_id += 1;
            let Some(sample) = self
                .mp4
                .read_sample(self.track_id, sample_id)
                .map_err(|error| format!("Could not read MP4 AAC sample: {error}"))?
            else {
                continue;
            };
            let decoded_len = {
                let decoded = self.decoder.decode_packet(
                    sample.start_time,
                    u64::from(sample.duration),
                    &sample.bytes,
                )?;
                self.staging.clear();
                self.staging.extend_from_slice(decoded);
                decoded.len()
            };
            let channels = usize::from(self.decoder.format().channels());
            if decoded_len == 0 || channels == 0 {
                continue;
            }
            let decoded_frames = decoded_len / channels;
            if self.pending_skip_frames >= decoded_frames {
                self.pending_skip_frames -= decoded_frames;
                self.staging.clear();
                continue;
            }
            self.staging_offset = self.pending_skip_frames * channels;
            self.pending_skip_frames = 0;
            return Ok(true);
        }
        Ok(false)
    }
}

impl StreamingAudioDecoder for Mp4AacAudioSource {
    fn info(&self) -> superiorteams_media_engine::AudioStreamInfo {
        superiorteams_media_engine::AudioStreamInfo {
            format: self.decoder.format(),
            duration_ms: self.duration_ms,
        }
    }

    fn read_interleaved(&mut self, output: &mut [f32]) -> Result<usize, String> {
        let channels = usize::from(self.decoder.format().channels());
        let max_samples = (output.len() / channels) * channels;
        if max_samples == 0 {
            return Ok(0);
        }
        let mut written = 0;
        while written < max_samples {
            if self.staging_offset < self.staging.len() {
                let available = self.staging.len() - self.staging_offset;
                let take = ((available.min(max_samples - written)) / channels) * channels;
                if take == 0 {
                    break;
                }
                output[written..written + take].copy_from_slice(
                    &self.staging[self.staging_offset..self.staging_offset + take],
                );
                self.staging_offset += take;
                written += take;
                continue;
            }
            if !self.decode_next_sample_into_staging()? {
                break;
            }
        }
        Ok(written)
    }

    fn seek_ms(&mut self, position_ms: u64) -> Result<u64, String> {
        let clamped_ms = if self.duration_ms > 0 {
            position_ms.min(self.duration_ms)
        } else {
            position_ms
        };
        self.staging.clear();
        self.staging_offset = 0;
        self.pending_skip_frames = 0;
        self.decoder.reset();

        if self.sample_count == 0 {
            self.next_sample_id = 1;
            return Ok(0);
        }
        let target_ticks = (u128::from(clamped_ms) * u128::from(self.timescale) / 1_000) as u64;
        let target_sample_id = self
            .mp4
            .tracks()
            .get(&self.track_id)
            .map(|track| mp4_sample_id_for_ticks(track, target_ticks))
            .unwrap_or(1);

        // Prime AAC MDCT overlap with one preceding packet when seeking past
        // the start, discarding that priming packet's output.
        if target_sample_id > 1 {
            self.next_sample_id = target_sample_id - 1;
            if let Ok(Some(priming)) = self.mp4.read_sample(self.track_id, self.next_sample_id) {
                let _ = self.decoder.decode_packet(
                    priming.start_time,
                    u64::from(priming.duration),
                    &priming.bytes,
                );
            }
        }
        self.next_sample_id = target_sample_id;
        Ok(clamped_ms)
    }
}

pub(crate) fn create_audio_playback(
    path: PathBuf,
    cancelled: Arc<AtomicBool>,
) -> Result<AudioPlayback, String> {
    start_audio_playback_worker(
        move || {
            NativeMediaEngine::for_host()
                .audio_assets()
                .open_file_decoder(&path)
        },
        true,
        cancelled,
    )
}

fn start_audio_playback_worker<F>(
    open_source: F,
    start_playing: bool,
    cancelled: Arc<AtomicBool>,
) -> Result<AudioPlayback, String>
where
    F: FnOnce() -> Result<Box<dyn StreamingAudioDecoder>, String> + Send + 'static,
{
    if cancelled.load(Ordering::Acquire) {
        return Err("Audio preview cancelled".to_owned());
    }
    let position_frames = Arc::new(AtomicU64::new(0));
    let seek_epoch = Arc::new(AtomicU64::new(0));
    let playing = Arc::new(AtomicBool::new(start_playing));
    let finished = Arc::new(AtomicBool::new(false));
    let (commands, command_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let worker_position = position_frames.clone();
    let worker_seek_epoch = seek_epoch.clone();
    let worker_playing = playing.clone();
    let worker_finished = finished.clone();
    let worker_cancelled = cancelled.clone();
    let worker = thread::Builder::new()
        .name("superior-attachment-audio".into())
        .spawn(move || {
            run_attachment_audio_worker(
                open_source,
                start_playing,
                worker_cancelled,
                command_rx,
                ready_tx,
                worker_position,
                worker_seek_epoch,
                worker_playing,
                worker_finished,
            );
        })
        .map_err(|error| format!("Could not start native audio worker: {error}"))?;
    let (sample_rate, duration_ms) = match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(info)) => info,
        Ok(Err(error)) => {
            let _ = commands.send(AudioPlaybackCommand::Stop);
            let _ = worker.join();
            return Err(error);
        }
        Err(error) => {
            let _ = commands.send(AudioPlaybackCommand::Stop);
            let _ = worker.join();
            return Err(format!("Native audio output did not start: {error}"));
        }
    };
    Ok(AudioPlayback {
        position_frames,
        seek_epoch,
        playing,
        finished,
        commands,
        worker: Some(worker),
        duration_ms,
        sample_rate,
    })
}

enum NativeAudioSubmitError {
    Backpressure,
    Failed(String),
}

trait AttachmentAudioOutputSession {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn maximum_frames_per_buffer(&self) -> usize;
    fn frames_played(&self) -> u64;
    fn try_submit(&self, samples: &[f32]) -> Result<(), NativeAudioSubmitError>;
    fn stop(&mut self);
}

impl<S> AttachmentAudioOutputSession for ManagedMediaSession<S>
where
    S: ManagedMediaSessionPort + BufferedAudioPlaybackSessionPort + 'static,
    for<'a> S::Buffer<'a>: AudioPlaybackBufferPort,
{
    fn sample_rate(&self) -> u32 {
        self.native().playback_format().sample_rate_hz()
    }

    fn channels(&self) -> u16 {
        self.native().playback_format().channels()
    }

    fn maximum_frames_per_buffer(&self) -> usize {
        self.native().maximum_frames_per_buffer()
    }

    fn frames_played(&self) -> u64 {
        self.native().playback_frames_played()
    }

    fn try_submit(&self, samples: &[f32]) -> Result<(), NativeAudioSubmitError> {
        let channels = usize::from(self.channels());
        if channels == 0 || samples.is_empty() || !samples.len().is_multiple_of(channels) {
            return Err(NativeAudioSubmitError::Failed(
                "Native audio block has an invalid interleaved layout".into(),
            ));
        }
        let mut buffer = self.native().try_acquire_buffer().map_err(|error| {
            if S::is_acquire_backpressure(&error) {
                NativeAudioSubmitError::Backpressure
            } else {
                NativeAudioSubmitError::Failed(error.to_string())
            }
        })?;
        let maximum_samples = buffer
            .maximum_frames_per_channel()
            .checked_mul(channels)
            .ok_or_else(|| {
                NativeAudioSubmitError::Failed("Native audio buffer size overflowed".into())
            })?;
        if samples.len() > maximum_samples {
            return Err(NativeAudioSubmitError::Failed(
                "Native audio block exceeds the engine buffer capacity".into(),
            ));
        }
        buffer.samples_mut()[..samples.len()].copy_from_slice(samples);
        buffer.submit(samples.len() / channels).map_err(|error| {
            if <S::Buffer<'_> as AudioPlaybackBufferPort>::is_submit_backpressure(&error) {
                NativeAudioSubmitError::Backpressure
            } else {
                NativeAudioSubmitError::Failed(error.to_string())
            }
        })
    }

    fn stop(&mut self) {
        let _ = ManagedMediaSession::stop(self);
    }
}

fn open_attachment_audio_output() -> Result<Box<dyn AttachmentAudioOutputSession>, String> {
    #[cfg(target_os = "macos")]
    {
        let request = superiorteams_media_engine::MacAudioPlaybackConfig::new(2, 1_024)
            .map_err(|error| error.to_string())?;
        let session = NativeMediaEngine::for_host()
            .audio()
            .start_playback("attachment-preview", request)
            .map_err(|error| error.to_string())?;
        return Ok(Box::new(session));
    }

    #[cfg(target_os = "linux")]
    {
        let session = NativeMediaEngine::for_host()
            .audio()
            .start_playback("attachment-preview", None)
            .map_err(|error| error.to_string())?;
        return Ok(Box::new(session));
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    Err("Native media engine audio output is unavailable on this platform".into())
}

fn run_attachment_audio_worker<F>(
    open_source: F,
    start_playing: bool,
    cancelled: Arc<AtomicBool>,
    commands: mpsc::Receiver<AudioPlaybackCommand>,
    ready: mpsc::SyncSender<Result<(u32, u64), String>>,
    position_frames: Arc<AtomicU64>,
    seek_epoch: Arc<AtomicU64>,
    playing_state: Arc<AtomicBool>,
    finished_state: Arc<AtomicBool>,
) where
    F: FnOnce() -> Result<Box<dyn StreamingAudioDecoder>, String>,
{
    if cancelled.load(Ordering::Acquire) {
        let _ = ready.send(Err("Audio preview cancelled".to_owned()));
        return;
    }
    let mut source = match open_source() {
        Ok(source) => source,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if cancelled.load(Ordering::Acquire) {
        let _ = ready.send(Err("Audio preview cancelled".to_owned()));
        return;
    }
    let stream_info = source.info();
    let mut output = match open_attachment_audio_output() {
        Ok(output) => output,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut sample_rate = output.sample_rate();
    let mut channels = usize::from(output.channels());
    let Ok(target_format) = AudioFormat::new(sample_rate, output.channels()) else {
        output.stop();
        let _ = ready.send(Err(
            "Native audio output reported an invalid format".to_owned()
        ));
        return;
    };
    let mut converter = match StreamingAudioConverter::try_new(
        stream_info.format,
        target_format,
        AUDIO_STREAM_INPUT_FRAMES,
    ) {
        Ok(converter) => converter,
        Err(error) => {
            output.stop();
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let duration_ms = stream_info.duration_ms;
    let mut total_output_frames =
        (u128::from(duration_ms) * u128::from(sample_rate.max(1)) / 1_000) as u64;
    let mut max_submit_frames = output
        .maximum_frames_per_buffer()
        .min(AUDIO_OUTPUT_CHUNK_FRAMES)
        .max(1);
    let mut submit_buf = vec![0.0_f32; max_submit_frames * channels];
    let mut pending_samples = 0_usize;

    if ready.send(Ok((sample_rate, duration_ms))).is_err() {
        output.stop();
        return;
    }

    let mut cursor = 0_u64;
    let mut session_base_frame = 0_u64;
    let mut local_seek_epoch = 0_u64;
    let mut deferred_command = None;
    let mut playing = start_playing;
    playing_state.store(playing, Ordering::Release);

    loop {
        let mut stop_requested = false;
        let mut latest_seek: Option<(u64, u64)> = None;
        while let Some(command) = deferred_command.take().or_else(|| commands.try_recv().ok()) {
            match command {
                AudioPlaybackCommand::SetPlaying(value) => {
                    playing = value;
                    playing_state.store(value, Ordering::Release);
                }
                AudioPlaybackCommand::Seek(position_ms, epoch) => {
                    latest_seek = Some((position_ms, epoch));
                }
                AudioPlaybackCommand::Stop => {
                    stop_requested = true;
                    break;
                }
            }
        }
        if stop_requested {
            break;
        }

        if let Some((position_ms, epoch)) = latest_seek {
            output.stop();
            pending_samples = 0;
            converter.reset();
            match source
                .seek_ms(position_ms)
                .and_then(|landed| open_attachment_audio_output().map(|out| (landed, out)))
            {
                Ok((landed_ms, replacement)) => {
                    output = replacement;
                    sample_rate = output.sample_rate();
                    channels = usize::from(output.channels());
                    if let Ok(new_target) = AudioFormat::new(sample_rate, output.channels())
                        && new_target != converter.target_format()
                        && let Ok(rebuilt) = StreamingAudioConverter::try_new(
                            stream_info.format,
                            new_target,
                            AUDIO_STREAM_INPUT_FRAMES,
                        )
                    {
                        converter = rebuilt;
                    }
                    total_output_frames =
                        (u128::from(duration_ms) * u128::from(sample_rate.max(1)) / 1_000) as u64;
                    max_submit_frames = output
                        .maximum_frames_per_buffer()
                        .min(AUDIO_OUTPUT_CHUNK_FRAMES)
                        .max(1);
                    let required_buf = max_submit_frames * channels;
                    if submit_buf.len() != required_buf {
                        submit_buf.resize(required_buf, 0.0);
                    }
                    let target =
                        (u128::from(landed_ms) * u128::from(sample_rate.max(1)) / 1_000) as u64;
                    let target = if total_output_frames > 0 {
                        target.min(total_output_frames)
                    } else {
                        target
                    };
                    local_seek_epoch = epoch;
                    session_base_frame = target;
                    cursor = target;
                    if local_seek_epoch == seek_epoch.load(Ordering::Acquire) {
                        position_frames.store(target, Ordering::Release);
                    }
                    let at_end = duration_ms > 0 && landed_ms >= duration_ms;
                    finished_state.store(at_end, Ordering::Release);
                    if at_end {
                        playing = false;
                        playing_state.store(false, Ordering::Release);
                    }
                }
                Err(_) => {
                    playing_state.store(false, Ordering::Release);
                    finished_state.store(true, Ordering::Release);
                    break;
                }
            }
        }

        let played = session_base_frame.saturating_add(output.frames_played());
        let clamped_played = if total_output_frames > 0 {
            played.min(total_output_frames)
        } else {
            played
        };
        if local_seek_epoch == seek_epoch.load(Ordering::Acquire) {
            position_frames.store(clamped_played, Ordering::Release);
        }

        #[cfg(target_os = "linux")]
        let mut output_backpressured = false;
        if playing {
            if pending_samples == 0 && !converter.is_drained() {
                if let Err(_) = converter.fill_from(|buf| source.read_interleaved(buf)) {
                    finished_state.store(true, Ordering::Release);
                    playing_state.store(false, Ordering::Release);
                    playing = false;
                } else {
                    pending_samples = converter.convert_into(&mut submit_buf);
                    if pending_samples == 0 && !converter.is_eof() {
                        if let Err(_) = converter.fill_from(|buf| source.read_interleaved(buf)) {
                            finished_state.store(true, Ordering::Release);
                            playing_state.store(false, Ordering::Release);
                            playing = false;
                        } else {
                            pending_samples = converter.convert_into(&mut submit_buf);
                        }
                    }
                }
            }

            if pending_samples > 0 {
                if cursor.saturating_sub(played) < (max_submit_frames as u64 * 2) {
                    match output.try_submit(&submit_buf[..pending_samples]) {
                        Ok(()) => {
                            cursor += (pending_samples / channels) as u64;
                            pending_samples = 0;
                        }
                        Err(NativeAudioSubmitError::Backpressure) => {
                            #[cfg(target_os = "linux")]
                            {
                                output_backpressured = true;
                            }
                        }
                        Err(NativeAudioSubmitError::Failed(error)) => {
                            eprintln!("[attachment-audio] native output submit failed: {error}");
                            finished_state.store(true, Ordering::Release);
                            playing_state.store(false, Ordering::Release);
                            playing = false;
                        }
                    }
                } else {
                    #[cfg(target_os = "linux")]
                    {
                        // The worker's two-buffer cap is full. Give the native device
                        // time to consume samples before trying to submit again.
                        output_backpressured = true;
                    }
                }
            } else if converter.is_drained() && played >= cursor {
                finished_state.store(true, Ordering::Release);
                playing_state.store(false, Ordering::Release);
                playing = false;
            }
        }

        #[cfg(target_os = "linux")]
        if !playing {
            // A paused preview has no audio buffers to refill. Wait for control
            // commands so pause/seek/stop remain immediate without polling at
            // 100 Hz; the timeout lets the final queued audio position settle.
            match commands.recv_timeout(Duration::from_millis(50)) {
                Ok(command) => deferred_command = Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            if output_backpressured {
                // Bound the wait to a quarter of the two-buffer audio horizon,
                // with a 2–8 ms range so small native buffers stay responsive.
                let backoff_ms = max_submit_frames
                    .saturating_mul(500)
                    .checked_div(sample_rate.max(1) as usize)
                    .unwrap_or(0)
                    .clamp(2, 8) as u64;
                thread::sleep(Duration::from_millis(backoff_ms));
            } else {
                // Keep the existing refill cadence while playing to avoid underruns.
                thread::sleep(Duration::from_millis(2));
            }
        }
        #[cfg(not(target_os = "linux"))]
        thread::sleep(if playing {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(10)
        });
    }
    output.stop();
}
