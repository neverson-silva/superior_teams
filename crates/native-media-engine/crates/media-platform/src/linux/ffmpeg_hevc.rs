//! Software Linux HEVC Main/Main10 sessions backed by FFmpeg.
//!
//! This module deliberately never probes codec hardware. The encoder is
//! selected by its exact `libx265` name and the decoder by FFmpeg's software
//! `hevc` decoder. Input/output queues and individual packets are bounded.

use std::{
    collections::VecDeque,
    io::{Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_queue::ArrayQueue;
use superiorteams_media_core::{
    clock::TimestampClockDomain,
    codec::{
        EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoPacketQueue,
        EncodedVideoStreamConfig, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
    },
    frame::{
        Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};

use super::super::{command_output_text, run_bounded_command};

const FINISH_TIMEOUT: Duration = Duration::from_secs(30);
const INPUT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const READ_CHUNK_BYTES: usize = 64 * 1024;
pub(super) const MAX_ACCESS_UNIT_BYTES: usize = 32 * 1024 * 1024;
const MAX_DIAGNOSTIC_BYTES: usize = 8 * 1024;

#[derive(Default)]
pub(super) struct HevcSoftwareEncoderMetrics {
    pub frames_output: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub packet_bytes_copied: AtomicU64,
    pub process_input_bytes_written: AtomicU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct HevcSpsProfile {
    pub profile: VideoCodecProfile,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
pub(super) struct HevcSoftwareDecoderMetrics {
    pub frames_output: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub process_input_bytes_written: AtomicU64,
    pub output_bytes_copied: AtomicU64,
}

pub(super) fn probe_encoder() -> Result<(), String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", "-encoders"])?;
    if !output.status.success() {
        return Err(format!(
            "FFmpeg encoder listing failed: {}",
            command_output_text(&output)
        ));
    }
    let listing = output_text(&output);
    if listing
        .lines()
        .any(|line| line.split_whitespace().any(|field| field == "libx265"))
    {
        Ok(())
    } else {
        Err("FFmpeg does not expose the libx265 software encoder".into())
    }
}

pub(super) fn probe_decoder() -> Result<(), String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", "-decoders"])?;
    if !output.status.success() {
        return Err(format!(
            "FFmpeg decoder listing failed: {}",
            command_output_text(&output)
        ));
    }
    let listing = output_text(&output);
    if listing
        .lines()
        .any(|line| line.split_whitespace().any(|field| field == "hevc"))
    {
        Ok(())
    } else {
        Err("FFmpeg does not expose the software hevc decoder".into())
    }
}

/// Validates that a bounded Annex-B probe produced the requested number of
/// complete Main 8-bit 4:2:0 access units, including parameter sets.
pub(super) fn validate_hevc_main_probe_bitstream(
    bytes: &[u8],
    width: u32,
    height: u32,
    minimum_access_units: usize,
) -> Result<usize, String> {
    validate_hevc_probe_bitstream(
        bytes,
        width,
        height,
        VideoCodecProfile::HevcMain,
        minimum_access_units,
    )
}

pub(super) fn validate_hevc_main10_probe_bitstream(
    bytes: &[u8],
    width: u32,
    height: u32,
    minimum_access_units: usize,
) -> Result<usize, String> {
    validate_hevc_probe_bitstream(
        bytes,
        width,
        height,
        VideoCodecProfile::HevcMain10,
        minimum_access_units,
    )
}

fn validate_hevc_probe_bitstream(
    bytes: &[u8],
    width: u32,
    height: u32,
    expected_profile: VideoCodecProfile,
    minimum_access_units: usize,
) -> Result<usize, String> {
    let mut parser = HevcAccessUnitParser::default();
    let mut access_units = Vec::new();
    parser.push(bytes, |access_unit| {
        access_units.push(access_unit);
        Ok(())
    })?;
    parser.finish(|access_unit| {
        access_units.push(access_unit);
        Ok(())
    })?;
    if access_units.len() < minimum_access_units {
        return Err(format!(
            "HEVC encoder produced {} access unit(s); expected at least {minimum_access_units}",
            access_units.len()
        ));
    }
    for (index, access_unit) in access_units.iter().enumerate() {
        let sets = access_unit.parameter_sets();
        let [Some(_vps), Some(sps), Some(_pps)] = sets else {
            return Err(format!(
                "HEVC encoder access unit {index} did not contain VPS/SPS/PPS"
            ));
        };
        let parsed = hevc_sps_profile_dimensions(&sps);
        if !parsed.is_some_and(|parsed| {
            parsed.profile == expected_profile && (parsed.width, parsed.height) == (width, height)
        }) {
            return Err(format!(
                "HEVC encoder access unit {index} did not describe {expected_profile:?} 4:2:0 at {width}x{height}"
            ));
        }
    }
    Ok(access_units.len())
}

fn output_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

enum HevcInputCommand {
    Write(Vec<u8>, std::sync::mpsc::SyncSender<Result<(), String>>),
}

struct HevcInputWriter {
    sender: Option<std::sync::mpsc::SyncSender<HevcInputCommand>>,
    thread: Option<JoinHandle<()>>,
}

impl HevcInputWriter {
    fn spawn(stdin: ChildStdin, name: &'static str) -> Result<Self, String> {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut stdin = stdin;
                while let Ok(HevcInputCommand::Write(bytes, reply)) = receiver.recv() {
                    let result = stdin
                        .write_all(&bytes)
                        .map_err(|error| format!("FFmpeg input pipe write failed: {error}"));
                    let failed = result.is_err();
                    let _ = reply.send(result);
                    if failed {
                        break;
                    }
                }
            })
            .map_err(|error| format!("could not start FFmpeg HEVC input writer: {error}"))?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }

    fn write(&mut self, bytes: Vec<u8>, timeout: Duration) -> Result<(), String> {
        let sender = self
            .sender
            .as_ref()
            .ok_or_else(|| "FFmpeg HEVC input writer is closed".to_owned())?;
        let (reply, result) = std::sync::mpsc::sync_channel(1);
        sender
            .send(HevcInputCommand::Write(bytes, reply))
            .map_err(|_| "FFmpeg HEVC input writer stopped".to_owned())?;
        result.recv_timeout(timeout).map_err(|error| match error {
            std::sync::mpsc::RecvTimeoutError::Timeout => format!(
                "FFmpeg HEVC input write exceeded its {} ms deadline",
                timeout.as_millis()
            ),
            std::sync::mpsc::RecvTimeoutError::Disconnected => {
                "FFmpeg HEVC input writer stopped before acknowledging the write".to_owned()
            }
        })?
    }

    fn close_sender(&mut self) {
        self.sender.take();
    }

    fn join(mut self) -> Result<(), String> {
        self.close_sender();
        self.thread
            .take()
            .ok_or_else(|| "FFmpeg HEVC input writer thread is unavailable".to_owned())?
            .join()
            .map_err(|_| "FFmpeg HEVC input writer panicked".to_owned())
    }
}

fn spawn_input_writer(stdin: ChildStdin, name: &'static str) -> Result<HevcInputWriter, String> {
    HevcInputWriter::spawn(stdin, name)
}

pub(super) struct FfmpegHevcEncoder {
    input_writer: Option<HevcInputWriter>,
    child: Option<Child>,
    output_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<String>>,
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<HevcSoftwareEncoderMetrics>,
    frame_bytes: usize,
    profile: VideoCodecProfile,
    finished: bool,
}

impl FfmpegHevcEncoder {
    pub(super) fn open(
        config: VideoEncoderConfig,
        packet_queue: Arc<EncodedVideoPacketQueue>,
        stream_config: Arc<Mutex<Option<Arc<EncodedVideoStreamConfig>>>>,
        metrics: Arc<HevcSoftwareEncoderMetrics>,
    ) -> Result<Self, String> {
        probe_encoder()?;
        Self::open_with_arguments(
            config,
            hevc_encoder_arguments(config),
            packet_queue,
            stream_config,
            metrics,
        )
    }

    /// Reuse the bounded HEVC Annex-B packet pipeline with a caller-selected
    /// FFmpeg device/codec command. The software `open` path keeps its exact
    /// argument builder and delegates here unchanged.
    pub(super) fn open_with_arguments(
        config: VideoEncoderConfig,
        arguments: Vec<String>,
        packet_queue: Arc<EncodedVideoPacketQueue>,
        stream_config: Arc<Mutex<Option<Arc<EncodedVideoStreamConfig>>>>,
        metrics: Arc<HevcSoftwareEncoderMetrics>,
    ) -> Result<Self, String> {
        let frame_bytes = hevc_frame_len(config.profile, config.width, config.height)?;
        let mut child = Command::new("ffmpeg")
            .args(arguments.iter().map(String::as_str))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start FFmpeg libx265 encoder: {error}"))?;
        let Some(stdin) = child.stdin.take() else {
            stop_child(&mut child);
            return Err("FFmpeg HEVC encoder stdin was not created".into());
        };
        let Some(stdout) = child.stdout.take() else {
            stop_child(&mut child);
            return Err("FFmpeg HEVC encoder stdout was not created".into());
        };
        let Some(stderr) = child.stderr.take() else {
            stop_child(&mut child);
            return Err("FFmpeg HEVC encoder stderr was not created".into());
        };

        let metadata = Arc::new(ArrayQueue::new(
            packet_queue.metrics().capacity.saturating_add(4).max(4),
        ));
        let terminal_error = Arc::new(Mutex::new(None));
        let output_thread = match spawn_encoder_reader(
            stdout,
            EncoderReaderContext {
                metadata: Arc::clone(&metadata),
                packet_queue,
                stream_config,
                terminal_error: Arc::clone(&terminal_error),
                metrics: Arc::clone(&metrics),
                width: config.width,
                height: config.height,
                profile: config.profile,
            },
        ) {
            Ok(thread) => thread,
            Err(error) => {
                stop_child(&mut child);
                return Err(error);
            }
        };
        let stderr_thread =
            match spawn_stderr_reader(stderr, "superiorteams-ffmpeg-hevc-encoder-stderr") {
                Ok(thread) => thread,
                Err(error) => {
                    stop_child(&mut child);
                    let _ = output_thread.join();
                    return Err(error);
                }
            };
        let input_writer =
            match spawn_input_writer(stdin, "superiorteams-ffmpeg-hevc-encoder-input") {
                Ok(writer) => writer,
                Err(error) => {
                    stop_child(&mut child);
                    let _ = output_thread.join();
                    let _ = stderr_thread.join();
                    return Err(error);
                }
            };

        Ok(Self {
            input_writer: Some(input_writer),
            child: Some(child),
            output_thread: Some(output_thread),
            stderr_thread: Some(stderr_thread),
            metadata,
            terminal_error,
            metrics,
            frame_bytes,
            profile: config.profile,
            finished: false,
        })
    }

    pub(super) fn submit(
        &mut self,
        frame: Vec<u8>,
        frame_metadata: EncodedVideoPacketMetadata,
    ) -> Result<(), String> {
        if self.finished {
            return Err("FFmpeg HEVC encoder has already finished".into());
        }
        if let Some(error) = self.terminal_error() {
            return Err(error);
        }
        if self.input_writer.is_none() {
            return Err("FFmpeg HEVC encoder input is closed".into());
        }
        if frame.len() != self.frame_bytes {
            return Err(format!(
                "HEVC software encoder received {} {:?} bytes; expected {}",
                frame.len(),
                self.profile,
                self.frame_bytes
            ));
        }
        self.metadata
            .push(frame_metadata)
            .map_err(|_| "FFmpeg HEVC encoder metadata queue is full".to_owned())?;
        let input_bytes = frame.len();
        let result = self
            .input_writer
            .as_mut()
            .ok_or_else(|| "FFmpeg HEVC encoder input is closed".to_owned())?
            .write(frame, INPUT_WRITE_TIMEOUT);
        if let Err(error) = result {
            let detail = format!("could not submit NV12 frame to FFmpeg HEVC encoder: {error}");
            self.set_terminal_error(detail.clone());
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
            }
            return Err(detail);
        }
        self.metrics
            .process_input_bytes_written
            .fetch_add(input_bytes as u64, Ordering::Relaxed);
        Ok(())
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        if let Some(writer) = self.input_writer.as_mut() {
            writer.close_sender();
        }
        let (status, wait_error) = wait_for_child(&mut self.child, FINISH_TIMEOUT, "HEVC encoder");
        if let Some(writer) = self.input_writer.take() {
            let _ = writer.join();
        }
        let reader_panicked = self
            .output_thread
            .take()
            .is_some_and(|reader| reader.join().is_err());
        let stderr = self
            .stderr_thread
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        if let Some(error) = wait_error {
            return Err(error);
        }
        if reader_panicked {
            return Err("FFmpeg HEVC encoder output reader panicked".into());
        }
        if let Some(error) = self.terminal_error() {
            return Err(error);
        }
        if let Some(status) = status.filter(|status| !status.success()) {
            return Err(format!(
                "FFmpeg libx265 encoder exited with {status}: {}",
                stderr.trim()
            ));
        }
        if !self.metadata.is_empty() {
            return Err(format!(
                "FFmpeg libx265 encoder ended with {} frame(s) lacking an access unit",
                self.metadata.len()
            ));
        }
        Ok(())
    }

    fn terminal_error(&self) -> Option<String> {
        self.terminal_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
    }

    fn set_terminal_error(&self, detail: String) {
        if let Ok(mut error) = self.terminal_error.lock() {
            *error = Some(detail);
        }
    }
}

impl Drop for FfmpegHevcEncoder {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Some(writer) = self.input_writer.as_mut() {
            writer.close_sender();
        }
        stop_child_option(&mut self.child);
        if let Some(writer) = self.input_writer.take() {
            let _ = writer.join();
        }
        if let Some(reader) = self.output_thread.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_thread.take() {
            let _ = reader.join();
        }
    }
}

struct EncoderReaderContext {
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    packet_queue: Arc<EncodedVideoPacketQueue>,
    stream_config: Arc<Mutex<Option<Arc<EncodedVideoStreamConfig>>>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<HevcSoftwareEncoderMetrics>,
    width: u32,
    height: u32,
    profile: VideoCodecProfile,
}

fn spawn_encoder_reader(
    stdout: ChildStdout,
    context: EncoderReaderContext,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("superiorteams-ffmpeg-hevc-reader".into())
        .spawn(move || {
            let result = read_encoder_output(stdout, &context);
            if let Err(error) = result
                && let Ok(mut terminal) = context.terminal_error.lock()
            {
                *terminal = Some(error);
            }
        })
        .map_err(|error| format!("could not start FFmpeg HEVC output reader: {error}"))
}

fn read_encoder_output(
    mut stdout: ChildStdout,
    context: &EncoderReaderContext,
) -> Result<(), String> {
    let mut parser = HevcAccessUnitParser::default();
    let mut chunk = vec![0; READ_CHUNK_BYTES];
    loop {
        let count = stdout
            .read(&mut chunk)
            .map_err(|error| format!("could not read FFmpeg HEVC output: {error}"))?;
        if count == 0 {
            break;
        }
        parser.push(&chunk[..count], |access_unit| {
            publish_access_unit(access_unit, context)
        })?;
    }
    parser.finish(|access_unit| publish_access_unit(access_unit, context))
}

fn publish_access_unit(
    access_unit: HevcAccessUnit,
    context: &EncoderReaderContext,
) -> Result<(), String> {
    let metadata = context
        .metadata
        .pop()
        .ok_or_else(|| "FFmpeg emitted an HEVC access unit without a matching frame".to_owned())?;
    let mut packet_bytes = Vec::with_capacity(access_unit.byte_len);
    for nal in &access_unit.nals {
        let length = u32::try_from(nal.len())
            .map_err(|_| "FFmpeg emitted an HEVC NAL larger than 4 GiB".to_owned())?;
        packet_bytes.extend_from_slice(&length.to_be_bytes());
        packet_bytes.extend_from_slice(nal);
    }
    if packet_bytes.is_empty() || packet_bytes.len() > MAX_ACCESS_UNIT_BYTES {
        context
            .metrics
            .frames_dropped
            .fetch_add(1, Ordering::Relaxed);
        return Err(format!(
            "FFmpeg HEVC access unit has {} bytes; valid range is 1..={MAX_ACCESS_UNIT_BYTES}",
            packet_bytes.len()
        ));
    }

    let mut configured = context
        .stream_config
        .lock()
        .map_err(|_| "FFmpeg HEVC stream configuration lock was poisoned".to_owned())?;
    if configured.is_none() {
        let parameter_sets = access_unit.parameter_sets();
        if parameter_sets.iter().any(Option::is_none) {
            return Err("FFmpeg libx265 output did not include VPS/SPS/PPS".into());
        }
        let parameter_sets = parameter_sets.into_iter().flatten().collect::<Vec<_>>();
        let parsed = hevc_sps_profile_dimensions(&parameter_sets[1])
            .ok_or_else(|| "FFmpeg libx265 emitted an unsupported HEVC SPS".to_owned())?;
        if parsed.profile != context.profile
            || (parsed.width, parsed.height) != (context.width, context.height)
        {
            return Err(format!(
                "FFmpeg libx265 emitted {:?} {}x{}; configured {:?} {}x{}",
                parsed.profile,
                parsed.width,
                parsed.height,
                context.profile,
                context.width,
                context.height
            ));
        }
        let created = EncodedVideoStreamConfig::new(
            VideoCodec::Hevc,
            context.width,
            context.height,
            4,
            parameter_sets,
        )
        .map_err(|error| format!("FFmpeg HEVC VPS/SPS/PPS were invalid: {error}"))?;
        *configured = Some(Arc::new(created));
    }
    drop(configured);

    let packet = EncodedVideoPacket::new(
        EncodedVideoPacketMetadata {
            keyframe: Some(access_unit.keyframe),
            ..metadata
        },
        packet_bytes,
    )
    .map_err(|error| format!("could not create FFmpeg HEVC packet: {error}"))?;
    context
        .metrics
        .packet_bytes_copied
        .fetch_add(packet.payload_len() as u64, Ordering::Relaxed);
    match context.packet_queue.try_push(packet) {
        Ok(()) => {
            context
                .metrics
                .frames_output
                .fetch_add(1, Ordering::Relaxed);
        }
        Err(_) => {
            context
                .metrics
                .frames_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[derive(Default)]
struct HevcAccessUnitParser {
    buffer: Vec<u8>,
    current: Vec<Vec<u8>>,
    current_bytes: usize,
    has_vcl: bool,
    keyframe: bool,
    parameter_sets: [Option<Vec<u8>>; 3],
}

struct HevcAccessUnit {
    nals: Vec<Vec<u8>>,
    byte_len: usize,
    keyframe: bool,
    parameter_sets: [Option<Vec<u8>>; 3],
}

impl HevcAccessUnit {
    fn parameter_sets(&self) -> [Option<Vec<u8>>; 3] {
        self.parameter_sets.clone()
    }
}

impl HevcAccessUnitParser {
    fn push(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(HevcAccessUnit) -> Result<(), String>,
    ) -> Result<(), String> {
        self.buffer.extend_from_slice(bytes);
        loop {
            let Some((first_start, first_prefix)) = find_start_code(&self.buffer, 0) else {
                if self.buffer.len() > 4 && self.buffer.iter().any(|byte| *byte != 0) {
                    return Err("FFmpeg HEVC output did not contain an Annex-B start code".into());
                }
                break;
            };
            if first_start > 0 {
                if self.buffer[..first_start].iter().any(|byte| *byte != 0) {
                    return Err("unexpected bytes precede the FFmpeg HEVC Annex-B stream".into());
                }
                self.buffer.drain(..first_start);
            }
            let Some((next_start, _)) = find_start_code(&self.buffer, first_prefix) else {
                break;
            };
            let nal = self.buffer[first_prefix..next_start].to_vec();
            self.buffer.drain(..next_start);
            if !nal.is_empty() {
                self.push_nal(nal, &mut emit)?;
            }
            if self.buffer.len() > MAX_ACCESS_UNIT_BYTES {
                return Err(
                    "FFmpeg HEVC output exceeded the bounded access-unit parser buffer".into(),
                );
            }
        }
        if self.current_bytes.saturating_add(self.buffer.len()) > MAX_ACCESS_UNIT_BYTES {
            return Err("FFmpeg HEVC access unit exceeds the 32 MiB limit".into());
        }
        Ok(())
    }

    fn finish(
        &mut self,
        mut emit: impl FnMut(HevcAccessUnit) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some((start, prefix)) = find_start_code(&self.buffer, 0) {
            if start > 0 && self.buffer[..start].iter().any(|byte| *byte != 0) {
                return Err("unexpected bytes precede the final FFmpeg HEVC NAL".into());
            }
            let nal = self.buffer[prefix..].to_vec();
            if !nal.is_empty() {
                self.push_nal(nal, &mut emit)?;
            }
        } else if self.buffer.iter().any(|byte| *byte != 0) {
            return Err("truncated FFmpeg HEVC Annex-B output".into());
        }
        self.buffer.clear();
        self.flush(&mut emit)
    }

    fn push_nal(
        &mut self,
        nal: Vec<u8>,
        emit: &mut impl FnMut(HevcAccessUnit) -> Result<(), String>,
    ) -> Result<(), String> {
        if nal.len() < 2 || nal[0] & 0x80 != 0 || nal[1] & 0x07 == 0 {
            return Err("FFmpeg emitted an invalid HEVC NAL header".into());
        }
        let nal_type = (nal[0] >> 1) & 0x3f;
        let begins_picture =
            (0..=31).contains(&nal_type) && hevc_first_slice_segment(&nal) == Some(true);
        if ((nal_type == 35) || begins_picture) && self.has_vcl {
            self.flush(emit)?;
        }
        if matches!(nal_type, 32..=34) {
            self.parameter_sets[(nal_type - 32) as usize] = Some(nal.clone());
        }
        self.current_bytes = self
            .current_bytes
            .checked_add(nal.len().saturating_add(4))
            .ok_or_else(|| "FFmpeg HEVC access-unit size overflow".to_owned())?;
        if self.current_bytes > MAX_ACCESS_UNIT_BYTES {
            return Err("FFmpeg HEVC access unit exceeds the 32 MiB limit".into());
        }
        if (0..=31).contains(&nal_type) {
            self.has_vcl = true;
            self.keyframe |= (16..=21).contains(&nal_type);
        }
        self.current.push(nal);
        Ok(())
    }

    fn flush(
        &mut self,
        emit: &mut impl FnMut(HevcAccessUnit) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.has_vcl {
            return Ok(());
        }
        emit(HevcAccessUnit {
            nals: std::mem::take(&mut self.current),
            byte_len: std::mem::take(&mut self.current_bytes),
            keyframe: std::mem::take(&mut self.keyframe),
            parameter_sets: self.parameter_sets.clone(),
        })?;
        self.has_vcl = false;
        Ok(())
    }
}

fn find_start_code(bytes: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut offset = from;
    while offset + 3 <= bytes.len() {
        if bytes.get(offset..offset + 4) == Some(&[0, 0, 0, 1]) {
            return Some((offset, 4));
        }
        if bytes.get(offset..offset + 3) == Some(&[0, 0, 1]) {
            return Some((offset, 3));
        }
        offset += 1;
    }
    None
}

fn hevc_first_slice_segment(nal: &[u8]) -> Option<bool> {
    let rbsp = remove_emulation_prevention(nal.get(2..)?)?;
    let mut reader = BitReader::new(&rbsp);
    reader.read_bit()
}

pub(super) fn hevc_sps_profile_dimensions(nal: &[u8]) -> Option<HevcSpsProfile> {
    if nal.len() < 4 || ((nal[0] >> 1) & 0x3f) != 33 || nal[0] & 0x80 != 0 || nal[1] & 0x07 == 0 {
        return None;
    }
    let rbsp = remove_emulation_prevention(&nal[2..])?;
    let mut bits = BitReader::new(&rbsp);
    bits.skip(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = bits.read_bits(3)?;
    if max_sub_layers_minus1 > 6 {
        return None;
    }
    bits.skip(1)?; // sps_temporal_id_nesting_flag
    let mut sub_layer_profile_present = [false; 7];
    let mut sub_layer_level_present = [false; 7];
    for index in 0..max_sub_layers_minus1 as usize {
        let profile_present = bits.read_bit()?;
        let level_present = bits.read_bit()?;
        sub_layer_profile_present[index] = profile_present;
        sub_layer_level_present[index] = level_present;
    }
    if max_sub_layers_minus1 > 0 {
        bits.skip((8 - max_sub_layers_minus1 as usize) * 2)?;
    }

    let profile_space = bits.read_bits(2)?;
    let _tier_flag = bits.read_bit()?;
    let profile_idc = bits.read_bits(5)?;
    let profile = match (profile_space, profile_idc) {
        (0, 1) => VideoCodecProfile::HevcMain,
        (0, 2) => VideoCodecProfile::HevcMain10,
        _ => return None,
    };
    bits.skip(32 + 48 + 8)?; // compatibility, constraints, level
    for index in 0..max_sub_layers_minus1 as usize {
        if sub_layer_profile_present[index] {
            bits.skip(2 + 1 + 5 + 32 + 48)?;
        }
        if sub_layer_level_present[index] {
            bits.skip(8)?;
        }
    }
    let _sps_id = bits.read_ue()?;
    let chroma_format_idc = bits.read_ue()?;
    if chroma_format_idc != 1 {
        return None;
    }
    let coded_width = bits.read_ue()?;
    let coded_height = bits.read_ue()?;
    if coded_width == 0 || coded_height == 0 {
        return None;
    }
    let conformance_window = bits.read_bit()?;
    let (left, right, top, bottom) = if conformance_window {
        (
            bits.read_ue()?,
            bits.read_ue()?,
            bits.read_ue()?,
            bits.read_ue()?,
        )
    } else {
        (0, 0, 0, 0)
    };
    let luma_bit_depth_minus8 = bits.read_ue()?;
    let chroma_bit_depth_minus8 = bits.read_ue()?;
    let required_bit_depth = match profile {
        VideoCodecProfile::HevcMain => 0,
        VideoCodecProfile::HevcMain10 => 2,
        _ => return None,
    };
    if luma_bit_depth_minus8 != required_bit_depth || chroma_bit_depth_minus8 != required_bit_depth
    {
        return None;
    }
    let width = coded_width.checked_sub(left.checked_add(right)?.checked_mul(2)?)?;
    let height = coded_height.checked_sub(top.checked_add(bottom)?.checked_mul(2)?)?;
    (width > 0 && height > 0).then_some(HevcSpsProfile {
        profile,
        width,
        height,
    })
}

pub(super) fn hevc_main_8bit_sps_dimensions(nal: &[u8]) -> Option<(u32, u32)> {
    hevc_sps_profile_dimensions(nal)
        .filter(|parsed| parsed.profile == VideoCodecProfile::HevcMain)
        .map(|parsed| (parsed.width, parsed.height))
}

pub(super) fn hevc_stream_profile(
    stream_config: &EncodedVideoStreamConfig,
) -> Result<HevcSpsProfile, String> {
    let mut parsed_profile = None;
    for sps in stream_config
        .parameter_sets()
        .filter(|nal| nal.len() >= 2 && ((nal[0] >> 1) & 0x3f) == 33)
    {
        let parsed = hevc_sps_profile_dimensions(sps)
            .ok_or_else(|| "HEVC SPS is not Main 8-bit or Main10 4:2:0".to_owned())?;
        if (parsed.width, parsed.height) != (stream_config.width(), stream_config.height()) {
            return Err(format!(
                "HEVC SPS dimensions {}x{} do not match stream configuration {}x{}",
                parsed.width,
                parsed.height,
                stream_config.width(),
                stream_config.height()
            ));
        }
        if parsed_profile.is_some_and(|previous: HevcSpsProfile| previous != parsed) {
            return Err("HEVC stream contains conflicting SPS profiles or dimensions".into());
        }
        parsed_profile = Some(parsed);
    }
    parsed_profile.ok_or_else(|| "HEVC stream configuration has no valid SPS".to_owned())
}

fn remove_emulation_prevention(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut zeroes = 0_u8;
    for byte in bytes.iter().copied() {
        if zeroes >= 2 && byte == 3 {
            zeroes = 0;
            continue;
        }
        output.push(byte);
        zeroes = if byte == 0 {
            zeroes.saturating_add(1)
        } else {
            0
        };
    }
    Some(output)
}

struct BitReader<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, index: 0 }
    }

    fn read_bit(&mut self) -> Option<bool> {
        let byte = *self.bytes.get(self.index / 8)?;
        let bit = byte & (1 << (7 - self.index % 8)) != 0;
        self.index = self.index.checked_add(1)?;
        Some(bit)
    }

    fn read_bits(&mut self, count: usize) -> Option<u32> {
        let mut value = 0_u32;
        for _ in 0..count {
            value = (value << 1) | u32::from(self.read_bit()?);
        }
        Some(value)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        for _ in 0..count {
            self.read_bit()?;
        }
        Some(())
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut leading_zeroes = 0_u32;
        while !self.read_bit()? {
            leading_zeroes += 1;
            if leading_zeroes > 31 {
                return None;
            }
        }
        let suffix = self.read_bits(leading_zeroes as usize)?;
        ((1_u32 << leading_zeroes) - 1).checked_add(suffix)
    }
}

pub(super) struct FfmpegHevcDecoder {
    input_writer: Option<HevcInputWriter>,
    child: Option<Child>,
    output_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<String>>,
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<HevcSoftwareDecoderMetrics>,
    finished: bool,
}

impl FfmpegHevcDecoder {
    pub(super) fn open(
        stream_config: &EncodedVideoStreamConfig,
        frames: Arc<ArrayQueue<VideoFrame>>,
        metrics: Arc<HevcSoftwareDecoderMetrics>,
    ) -> Result<Self, String> {
        probe_decoder()?;
        let profile = hevc_stream_profile(stream_config)?.profile;
        Self::open_with_arguments(
            stream_config,
            hevc_decoder_arguments(profile),
            frames,
            metrics,
        )
    }

    /// Reuse the bounded HEVC Main/Main10 validation and native-depth output
    /// worker with a caller-selected FFmpeg device/codec argument vector.
    pub(super) fn open_with_arguments(
        stream_config: &EncodedVideoStreamConfig,
        arguments: Vec<String>,
        frames: Arc<ArrayQueue<VideoFrame>>,
        metrics: Arc<HevcSoftwareDecoderMetrics>,
    ) -> Result<Self, String> {
        let stream_profile = hevc_stream_profile(stream_config)?;
        let profile = stream_profile.profile;
        let frame_bytes = hevc_frame_len(profile, stream_config.width(), stream_config.height())?;
        let mut child = Command::new("ffmpeg")
            .args(arguments.iter().map(String::as_str))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start FFmpeg software HEVC decoder: {error}"))?;
        let Some(stdin) = child.stdin.take() else {
            stop_child(&mut child);
            return Err("FFmpeg HEVC decoder stdin was not created".into());
        };
        let Some(stdout) = child.stdout.take() else {
            stop_child(&mut child);
            return Err("FFmpeg HEVC decoder stdout was not created".into());
        };
        let Some(stderr) = child.stderr.take() else {
            stop_child(&mut child);
            return Err("FFmpeg HEVC decoder stderr was not created".into());
        };
        let metadata = Arc::new(ArrayQueue::new(frames.capacity().saturating_add(8).max(8)));
        let terminal_error = Arc::new(Mutex::new(None));
        let output_thread = match spawn_decoder_reader(
            stdout,
            DecoderReaderContext {
                metadata: Arc::clone(&metadata),
                frames,
                terminal_error: Arc::clone(&terminal_error),
                metrics: Arc::clone(&metrics),
                width: stream_config.width(),
                height: stream_config.height(),
                frame_bytes,
                profile,
            },
        ) {
            Ok(thread) => thread,
            Err(error) => {
                stop_child(&mut child);
                return Err(error);
            }
        };
        let stderr_thread =
            match spawn_stderr_reader(stderr, "superiorteams-ffmpeg-hevc-decoder-stderr") {
                Ok(thread) => thread,
                Err(error) => {
                    stop_child(&mut child);
                    let _ = output_thread.join();
                    return Err(error);
                }
            };
        let input_writer =
            match spawn_input_writer(stdin, "superiorteams-ffmpeg-hevc-decoder-input") {
                Ok(writer) => writer,
                Err(error) => {
                    stop_child(&mut child);
                    let _ = output_thread.join();
                    let _ = stderr_thread.join();
                    return Err(error);
                }
            };
        let mut decoder = Self {
            input_writer: Some(input_writer),
            child: Some(child),
            output_thread: Some(output_thread),
            stderr_thread: Some(stderr_thread),
            metadata,
            terminal_error,
            metrics,
            finished: false,
        };
        for parameter_set in stream_config.parameter_sets() {
            decoder.write_annex_b_nal(parameter_set).map_err(|error| {
                let _ = decoder.finish();
                format!("could not submit HEVC parameter set to software decoder: {error}")
            })?;
        }
        Ok(decoder)
    }

    pub(super) fn submit(
        &mut self,
        annex_b: Vec<u8>,
        metadata: EncodedVideoPacketMetadata,
    ) -> Result<(), String> {
        if self.finished {
            return Err("FFmpeg HEVC decoder has already finished".into());
        }
        if let Some(error) = self.terminal_error() {
            return Err(error);
        }
        if self.input_writer.is_none() {
            return Err("FFmpeg HEVC decoder input is closed".into());
        }
        if self.metadata.len() == self.metadata.capacity() {
            return Err("FFmpeg HEVC decoder metadata queue is full".into());
        }
        self.metadata
            .push(metadata)
            .map_err(|_| "FFmpeg HEVC decoder metadata queue is full".to_owned())?;
        let input_bytes = annex_b.len();
        let result = self
            .input_writer
            .as_mut()
            .ok_or_else(|| "FFmpeg HEVC decoder input is closed".to_owned())?
            .write(annex_b, INPUT_WRITE_TIMEOUT);
        if let Err(error) = result {
            let detail = format!("could not submit Annex-B packet to FFmpeg HEVC decoder: {error}");
            self.set_terminal_error(detail.clone());
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
            }
            return Err(detail);
        }
        self.metrics
            .process_input_bytes_written
            .fetch_add(input_bytes as u64, Ordering::Relaxed);
        Ok(())
    }

    fn write_annex_b_nal(&mut self, nal: &[u8]) -> Result<(), String> {
        let mut bytes = Vec::with_capacity(nal.len().saturating_add(4));
        bytes.extend_from_slice(&[0, 0, 0, 1]);
        bytes.extend_from_slice(nal);
        let result = self
            .input_writer
            .as_mut()
            .ok_or_else(|| "FFmpeg HEVC decoder input is closed".to_owned())?
            .write(bytes, INPUT_WRITE_TIMEOUT);
        if let Err(error) = result {
            self.set_terminal_error(error.clone());
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        if let Some(writer) = self.input_writer.as_mut() {
            writer.close_sender();
        }
        let (status, wait_error) = wait_for_child(&mut self.child, FINISH_TIMEOUT, "HEVC decoder");
        if let Some(writer) = self.input_writer.take() {
            let _ = writer.join();
        }
        let reader_panicked = self
            .output_thread
            .take()
            .is_some_and(|reader| reader.join().is_err());
        let stderr = self
            .stderr_thread
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        if let Some(error) = wait_error {
            return Err(error);
        }
        if reader_panicked {
            return Err("FFmpeg HEVC decoder output reader panicked".into());
        }
        if let Some(error) = self.terminal_error() {
            return Err(error);
        }
        if let Some(status) = status.filter(|status| !status.success()) {
            return Err(format!(
                "FFmpeg software HEVC decoder exited with {status}: {}",
                stderr.trim()
            ));
        }
        if !self.metadata.is_empty() {
            return Err(format!(
                "FFmpeg software HEVC decoder ended with {} submitted packet(s) lacking a decoded frame",
                self.metadata.len()
            ));
        }
        Ok(())
    }

    fn terminal_error(&self) -> Option<String> {
        self.terminal_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
    }

    fn set_terminal_error(&self, detail: String) {
        if let Ok(mut error) = self.terminal_error.lock() {
            *error = Some(detail);
        }
    }
}

impl Drop for FfmpegHevcDecoder {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Some(writer) = self.input_writer.as_mut() {
            writer.close_sender();
        }
        stop_child_option(&mut self.child);
        if let Some(writer) = self.input_writer.take() {
            let _ = writer.join();
        }
        if let Some(reader) = self.output_thread.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_thread.take() {
            let _ = reader.join();
        }
    }
}

struct DecoderReaderContext {
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    frames: Arc<ArrayQueue<VideoFrame>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<HevcSoftwareDecoderMetrics>,
    width: u32,
    height: u32,
    frame_bytes: usize,
    profile: VideoCodecProfile,
}

fn spawn_decoder_reader(
    stdout: ChildStdout,
    context: DecoderReaderContext,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("superiorteams-ffmpeg-hevc-decoder-reader".into())
        .spawn(move || {
            let result = read_decoder_output(stdout, &context);
            if let Err(error) = result
                && let Ok(mut terminal) = context.terminal_error.lock()
            {
                *terminal = Some(error);
            }
        })
        .map_err(|error| format!("could not start FFmpeg HEVC decoder output reader: {error}"))
}

fn read_decoder_output(
    mut stdout: ChildStdout,
    context: &DecoderReaderContext,
) -> Result<(), String> {
    let mut pending = Vec::with_capacity(context.frame_bytes);
    let mut chunk = vec![0_u8; READ_CHUNK_BYTES.min(context.frame_bytes.max(1))];
    loop {
        let count = stdout
            .read(&mut chunk)
            .map_err(|error| format!("could not read FFmpeg HEVC decoder output: {error}"))?;
        if count == 0 {
            break;
        }
        pending.extend_from_slice(&chunk[..count]);
        while pending.len() >= context.frame_bytes {
            let remaining = pending.split_off(context.frame_bytes);
            let bytes = std::mem::replace(&mut pending, remaining);
            publish_decoded_frame(bytes, context)?;
        }
    }
    if !pending.is_empty() {
        return Err(format!(
            "FFmpeg HEVC decoder ended with a partial {:?} frame ({} of {} bytes)",
            context.profile,
            pending.len(),
            context.frame_bytes
        ));
    }
    Ok(())
}

fn publish_decoded_frame(bytes: Vec<u8>, context: &DecoderReaderContext) -> Result<(), String> {
    let metadata = context.metadata.pop().ok_or_else(|| {
        "FFmpeg decoded an HEVC frame without matching packet metadata".to_owned()
    })?;
    let (pixel_format, bit_depth, row_stride, luma_len) = match context.profile {
        VideoCodecProfile::HevcMain => {
            let y_bytes = (context.width as usize)
                .checked_mul(context.height as usize)
                .ok_or_else(|| "decoded HEVC frame dimensions overflow".to_owned())?;
            if bytes.len() != context.frame_bytes || bytes.len() != y_bytes + y_bytes / 2 {
                return Err("FFmpeg HEVC decoder returned an invalid NV12 frame size".into());
            }
            (PixelFormat::Nv12, 8, context.width as usize, y_bytes)
        }
        VideoCodecProfile::HevcMain10 => {
            let y_bytes = (context.width as usize)
                .checked_mul(context.height as usize)
                .and_then(|pixels| pixels.checked_mul(2))
                .ok_or_else(|| "decoded HEVC frame dimensions overflow".to_owned())?;
            if bytes.len() != context.frame_bytes || bytes.len() != y_bytes + y_bytes / 2 {
                return Err("FFmpeg HEVC decoder returned an invalid P010 frame size".into());
            }
            (PixelFormat::P010, 10, context.width as usize * 2, y_bytes)
        }
        _ => return Err("FFmpeg HEVC decoder received an unsupported profile".into()),
    };
    let format = VideoFormat {
        pixel_format,
        width: context.width,
        height: context.height,
        planes: vec![
            VideoPlaneLayout {
                offset: Some(0),
                row_stride,
                rows: context.height as usize,
            },
            VideoPlaneLayout {
                offset: Some(luma_len),
                row_stride,
                rows: context.height as usize / 2,
            },
        ],
        colorimetry: Colorimetry::default(),
        bit_depth,
    };
    let frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: metadata.sequence,
            timestamp_ns: metadata.timestamp_ns,
            clock_domain: TimestampClockDomain::Unknown,
            format,
        },
        Arc::<[u8]>::from(bytes),
    )
    .map_err(|error| format!("FFmpeg HEVC decoded frame was invalid: {error}"))?;
    context
        .metrics
        .output_bytes_copied
        .fetch_add(context.frame_bytes as u64, Ordering::Relaxed);
    match context.frames.push(frame) {
        Ok(()) => {
            context
                .metrics
                .frames_output
                .fetch_add(1, Ordering::Relaxed);
        }
        Err(_) => {
            context
                .metrics
                .frames_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

pub(super) fn nv12_frame_len(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err("HEVC Main software decode requires positive even dimensions".into());
    }
    let luma = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "HEVC frame dimensions overflow".to_owned())?;
    let size = luma
        .checked_add(luma / 2)
        .ok_or_else(|| "HEVC NV12 frame size overflow".to_owned())?;
    if size > 256 * 1024 * 1024 {
        return Err("HEVC decoded frame exceeds the 256 MiB software limit".into());
    }
    Ok(size)
}

pub(super) fn p010_frame_len(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err("HEVC Main10 software decode requires positive even dimensions".into());
    }
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or_else(|| "HEVC P010 frame size overflow".to_owned())?;
    if size > 256 * 1024 * 1024 {
        return Err("HEVC decoded P010 frame exceeds the 256 MiB software limit".into());
    }
    Ok(size)
}

pub(super) fn hevc_frame_len(
    profile: VideoCodecProfile,
    width: u32,
    height: u32,
) -> Result<usize, String> {
    match profile {
        VideoCodecProfile::HevcMain => nv12_frame_len(width, height),
        VideoCodecProfile::HevcMain10 => p010_frame_len(width, height),
        _ => Err("Linux software HEVC supports Main 8-bit and Main10 only".into()),
    }
}

fn hevc_encoder_arguments(
    config: superiorteams_media_core::codec::VideoEncoderConfig,
) -> Vec<String> {
    let (input_pixel_format, profile_name, output_pixel_format) = match config.profile {
        VideoCodecProfile::HevcMain => ("nv12", "main", "yuv420p"),
        VideoCodecProfile::HevcMain10 => ("p010le", "main10", "yuv420p10le"),
        _ => unreachable!("HEVC encoder profile is validated by the public adapter"),
    };
    let keyint = config.keyframe_interval.max(1).to_string();
    let size = format!("{}x{}", config.width, config.height);
    let framerate = format!(
        "{}/{}",
        config.frame_rate_numerator, config.frame_rate_denominator
    );
    let bitrate = config.target_bitrate_bps.to_string();
    let x265_parameters = format!(
        "repeat-headers=1:annexb=1:aud=1:bframes=0:keyint={keyint}:min-keyint={keyint}:scenecut=0:open-gop=0:rc-lookahead=0:pools=1:frame-threads=1:log-level=error"
    );
    [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostats",
        "-threads",
        "1",
        "-f",
        "rawvideo",
        "-pixel_format",
        input_pixel_format,
        "-video_size",
        &size,
        "-framerate",
        &framerate,
        "-i",
        "pipe:0",
        "-an",
        "-sn",
        "-dn",
        "-c:v",
        "libx265",
        "-preset",
        "ultrafast",
        "-tune",
        "zerolatency",
        "-profile:v",
        profile_name,
        "-pix_fmt",
        output_pixel_format,
        "-b:v",
        &bitrate,
        "-g",
        &keyint,
        "-bf",
        "0",
        "-threads",
        "1",
        "-x265-params",
        &x265_parameters,
        "-flush_packets",
        "1",
        "-f",
        "hevc",
        "pipe:1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn hevc_decoder_arguments(profile: VideoCodecProfile) -> Vec<String> {
    let output_pixel_format = match profile {
        VideoCodecProfile::HevcMain => "nv12",
        VideoCodecProfile::HevcMain10 => "p010le",
        _ => unreachable!("HEVC decoder profile is validated from the SPS"),
    };
    [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostats",
        "-threads",
        "1",
        "-f",
        "hevc",
        "-c:v",
        "hevc",
        "-i",
        "pipe:0",
        "-an",
        "-sn",
        "-dn",
        "-fps_mode",
        "passthrough",
        "-pix_fmt",
        output_pixel_format,
        "-f",
        "rawvideo",
        "pipe:1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn spawn_stderr_reader(
    mut stderr: impl Read + Send + 'static,
    name: &'static str,
) -> Result<JoinHandle<String>, String> {
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut retained = VecDeque::with_capacity(MAX_DIAGNOSTIC_BYTES);
            let mut chunk = [0_u8; 1024];
            loop {
                let count = match stderr.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => count,
                };
                for byte in &chunk[..count] {
                    if retained.len() == MAX_DIAGNOSTIC_BYTES {
                        retained.pop_front();
                    }
                    retained.push_back(*byte);
                }
            }
            let bytes: Vec<u8> = retained.into_iter().collect();
            String::from_utf8_lossy(&bytes).into_owned()
        })
        .map_err(|error| format!("could not start FFmpeg stderr reader: {error}"))
}

fn wait_for_child(
    child: &mut Option<Child>,
    timeout: Duration,
    label: &str,
) -> (Option<std::process::ExitStatus>, Option<String>) {
    let deadline = Instant::now() + timeout;
    let Some(child) = child.as_mut() else {
        return (None, None);
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return (Some(status), None),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                stop_child(child);
                return (
                    child.try_wait().ok().flatten(),
                    Some(format!(
                        "FFmpeg {label} exceeded its bounded finish timeout"
                    )),
                );
            }
            Err(error) => {
                stop_child(child);
                return (
                    child.try_wait().ok().flatten(),
                    Some(format!("could not wait for FFmpeg {label}: {error}")),
                );
            }
        }
    }
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn stop_child_option(child: &mut Option<Child>) {
    if let Some(child) = child.as_mut() {
        stop_child(child);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        process::{Command, Stdio},
        time::Duration,
    };

    use super::{HevcAccessUnitParser, HevcInputWriter, validate_hevc_main_probe_bitstream};
    use crate::linux::run_bounded_command;

    #[test]
    fn access_unit_parser_preserves_cabac_zero_word_bytes() {
        // The two zero bytes after this VCL header stand for cabac_zero_word.
        // The following 4-byte start code has an additional zero_byte.
        let annex_b = [
            0, 0, 0, 1, // VCL start code
            0x26, 0x01, 0x80, 0x00, 0x00, // IDR NAL + first slice + cabac_zero_word
            0, 0, 0, 1, // next NAL start code
            0x46, 0x01, 0x50, // AUD
        ];
        let mut parser = HevcAccessUnitParser::default();
        let mut access_units = Vec::new();
        parser
            .push(&annex_b, |access_unit| {
                access_units.push(access_unit);
                Ok(())
            })
            .expect("Annex-B framing should parse");
        parser
            .finish(|access_unit| {
                access_units.push(access_unit);
                Ok(())
            })
            .expect("the final access unit should flush");

        assert_eq!(access_units.len(), 1);
        assert_eq!(access_units[0].nals[0], [0x26, 0x01, 0x80, 0x00, 0x00]);
    }

    #[test]
    fn hevc_probe_validator_rejects_a_successful_process_without_packets() {
        let error = validate_hevc_main_probe_bitstream(&[], 64, 48, 2)
            .expect_err("empty output must not count as an encoder probe pass");
        assert!(error.contains("expected at least 2"));
    }

    #[test]
    fn hevc_probe_validator_accepts_two_real_main_access_units() {
        let output = run_bounded_command(
            "ffmpeg",
            &[
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                "1",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x48:rate=30/1",
                "-frames:v",
                "2",
                "-an",
                "-sn",
                "-dn",
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-profile:v",
                "main",
                "-pix_fmt",
                "yuv420p",
                "-x265-params",
                "repeat-headers=1:annexb=1:aud=1:bframes=0:pools=1:frame-threads=1:log-level=error",
                "-f",
                "hevc",
                "pipe:1",
            ],
        )
        .expect("bounded FFmpeg probe should finish");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            validate_hevc_main_probe_bitstream(&output.stdout, 64, 48, 2)
                .expect("the output contains two valid access units"),
            2
        );
    }

    #[test]
    fn ffmpeg_input_writer_returns_when_a_child_stops_reading() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep should be available on Linux test hosts");
        let stdin = child.stdin.take().expect("piped stdin");
        let mut writer = HevcInputWriter::spawn(stdin, "hevc-blocked-input-writer")
            .expect("writer thread should start");
        let error = writer
            .write(vec![0; 1024 * 1024], Duration::from_millis(50))
            .expect_err("the test child never reads its input");
        assert!(error.contains("deadline"));
        let _ = child.kill();
        let _ = child.wait();
        writer.close_sender();
        writer
            .join()
            .expect("killing the child should cancel the pipe write");
    }
}
