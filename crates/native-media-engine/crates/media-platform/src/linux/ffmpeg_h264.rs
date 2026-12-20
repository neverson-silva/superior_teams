//! Optional Linux H.264 hardware encode path backed by the host FFmpeg binary.
//! The process is used only after a synthetic-frame probe creates an encoder
//! session. Input/output pipes are bounded by the engine frame and packet
//! queues; the OpenH264 path remains the explicit fallback.

use std::{
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(feature = "test-fault-injection")]
use std::cell::Cell;

use crossbeam_queue::ArrayQueue;
use openh264::{
    OpenH264API,
    encoder::{BitRate, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, Profile},
    formats::YUVSlices,
};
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

use super::{
    CODEC_PROBE_TIMEOUT, command_output_text, drm_render_nodes, parse_vaapi_h264_profiles,
    run_bounded_command,
};

const PROCESS_FINISH_TIMEOUT: Duration = Duration::from_secs(5);
const ANNEX_B_READ_CHUNK: usize = 64 * 1024;

#[cfg(feature = "test-fault-injection")]
thread_local! {
    static FORCE_NVENC_PROBE_ONCE: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum H264HardwareDecoderDevice {
    Nvdec { cuda_ordinal: u32, cuvid: bool },
    Qsv { render_node: PathBuf },
    VulkanVideo { physical_device_index: usize },
    Vaapi { render_node: PathBuf },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum H264HardwareEncoderDevice {
    Nvenc { cuda_ordinal: u32 },
    Qsv { render_node: PathBuf },
    VulkanVideo { physical_device_index: usize },
    Vaapi { render_node: PathBuf, cqp: bool },
}

#[derive(Default)]
pub(super) struct H264HardwareEncoderMetrics {
    pub frames_output: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub packet_bytes_copied: AtomicU64,
    pub input_bytes_written: AtomicU64,
}

#[derive(Default)]
pub(super) struct H264HardwareDecoderMetrics {
    pub frames_output: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub output_bytes_copied: AtomicU64,
    pub input_bytes_written: AtomicU64,
}

pub(super) fn probe_h264_hardware_encoder(
    config: VideoEncoderConfig,
) -> Result<H264HardwareEncoderDevice, String> {
    #[cfg(not(feature = "test-fault-injection"))]
    {
        static CACHED: std::sync::OnceLock<Result<H264HardwareEncoderDevice, String>> =
            std::sync::OnceLock::new();
        return CACHED
            .get_or_init(|| probe_h264_hardware_encoder_uncached(config))
            .clone();
    }
    #[cfg(feature = "test-fault-injection")]
    probe_h264_hardware_encoder_uncached(config)
}

fn probe_h264_hardware_encoder_uncached(
    config: VideoEncoderConfig,
) -> Result<H264HardwareEncoderDevice, String> {
    let mut failures = Vec::new();

    #[cfg(feature = "test-fault-injection")]
    if FORCE_NVENC_PROBE_ONCE.with(|force| force.replace(false)) {
        let device = H264HardwareEncoderDevice::Nvenc { cuda_ordinal: 0 };
        match probe_ffmpeg_encoder(&device, config) {
            Ok(()) => return Ok(device),
            Err(reason) => failures.push(format!("injected NVENC candidate: {reason}")),
        }
    }

    let nvidia_gpu_count = std::fs::read_dir("/proc/driver/nvidia/gpus")
        .ok()
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0);

    for ordinal in 0..nvidia_gpu_count {
        let device = H264HardwareEncoderDevice::Nvenc {
            cuda_ordinal: ordinal as u32,
        };
        match probe_ffmpeg_encoder(&device, config) {
            Ok(()) => return Ok(device),
            Err(reason) => failures.push(format!("NVENC cuda:{ordinal}: {reason}")),
        }
    }

    match ffmpeg_h264_encoder_names() {
        Ok(names) if names.iter().any(|name| name == "h264_qsv") => {
            for render_node in drm_render_nodes() {
                let device = H264HardwareEncoderDevice::Qsv {
                    render_node: render_node.clone(),
                };
                match probe_ffmpeg_encoder(&device, config) {
                    Ok(()) => return Ok(device),
                    Err(reason) => failures.push(format!(
                        "Intel Quick Sync {}: {reason}",
                        render_node.display()
                    )),
                }
            }
        }
        Ok(_) => failures.push("FFmpeg build does not include the h264_qsv encoder".into()),
        Err(reason) => failures.push(format!("FFmpeg encoder enumeration failed: {reason}")),
    }

    for render_node in drm_render_nodes() {
        let Some(path) = render_node.to_str() else {
            continue;
        };
        let va_info_args = ["--display", "drm", "--device", path];
        match run_bounded_command("vainfo", &va_info_args) {
            Ok(output) if output.status.success() => {
                let text = command_output_text(&output);
                let (encode_profiles, _) = parse_vaapi_h264_profiles(&text);
                if encode_profiles.is_empty() {
                    failures.push(format!(
                        "VA-API {} has no advertised H.264 encode profile",
                        render_node.display()
                    ));
                    continue;
                }
            }
            Ok(output) => {
                failures.push(format!(
                    "VA-API {} did not initialize: {}",
                    render_node.display(),
                    command_output_text(&output)
                ));
                continue;
            }
            Err(reason) => {
                failures.push(format!(
                    "VA-API {} could not be probed: {reason}",
                    render_node.display()
                ));
                continue;
            }
        }

        let cbr_device = H264HardwareEncoderDevice::Vaapi {
            render_node: render_node.clone(),
            cqp: false,
        };
        match probe_ffmpeg_encoder(&cbr_device, config) {
            Ok(()) => return Ok(cbr_device),
            Err(reason) => {
                let cqp_device = H264HardwareEncoderDevice::Vaapi {
                    render_node,
                    cqp: true,
                };
                match probe_ffmpeg_encoder(&cqp_device, config) {
                    Ok(()) => return Ok(cqp_device),
                    Err(cqp_reason) => {
                        failures.push(format!("VA-API: {reason}; CQP fallback: {cqp_reason}"));
                    }
                }
            }
        }
    }

    match ffmpeg_h264_encoder_names() {
        Ok(names) if names.iter().any(|name| name == "h264_vulkan") => {
            match super::vulkan_hardware_device_indices() {
                Ok(device_indices) => {
                    for physical_device_index in device_indices {
                        let device = H264HardwareEncoderDevice::VulkanVideo {
                            physical_device_index,
                        };
                        match probe_ffmpeg_encoder(&device, config) {
                            Ok(()) => return Ok(device),
                            Err(reason) => failures.push(format!(
                                "Vulkan Video device {physical_device_index}: {reason}"
                            )),
                        }
                    }
                }
                Err(reason) => failures.push(format!("Vulkan Video device probe: {reason}")),
            }
        }
        Ok(_) => failures.push("FFmpeg build does not include the h264_vulkan encoder".into()),
        Err(reason) => failures.push(format!("FFmpeg encoder enumeration failed: {reason}")),
    }

    if failures.is_empty() {
        failures.push("no NVIDIA device or DRM render node is available".into());
    }
    Err(format!(
        "no usable Linux H.264 hardware encoder was found: {}",
        failures.join("; ")
    ))
}

pub(super) fn probe_h264_hardware_decoder(
    width: u32,
    height: u32,
) -> Result<H264HardwareDecoderDevice, String> {
    static CACHED: std::sync::OnceLock<Result<H264HardwareDecoderDevice, String>> =
        std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| probe_h264_hardware_decoder_uncached(width, height))
        .clone()
}

fn probe_h264_hardware_decoder_uncached(
    width: u32,
    height: u32,
) -> Result<H264HardwareDecoderDevice, String> {
    let decoder_names = ffmpeg_h264_decoder_names().map_err(|reason| {
        format!(
            "no usable Linux H.264 hardware decoder was found: FFmpeg decoder enumeration failed: {reason}"
        )
    })?;
    let has_native_h264 = decoder_names.iter().any(|name| name == "h264");
    let has_cuvid = decoder_names.iter().any(|name| name == "h264_cuvid");
    let has_qsv = decoder_names.iter().any(|name| name == "h264_qsv");
    let has_vulkan_hwaccel = has_native_h264
        && ffmpeg_h264_hwaccel_names().is_ok_and(|names| names.iter().any(|name| name == "vulkan"));
    if !has_native_h264 && !has_cuvid {
        let available = decoder_names
            .iter()
            .filter(|name| name.contains("h264"))
            .cloned()
            .collect::<Vec<_>>();
        return Err(format!(
            "no usable Linux H.264 hardware decoder was found: FFmpeg has no native H.264 or h264_cuvid decoder for hardware acceleration; available H.264 decoders: {}",
            if available.is_empty() {
                "none".to_owned()
            } else {
                available.join(", ")
            }
        ));
    }
    let bitstream = make_h264_decoder_probe_frame()?;
    let mut failures = Vec::new();
    let nvidia_gpu_count = std::fs::read_dir("/proc/driver/nvidia/gpus")
        .ok()
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0);

    for ordinal in 0..nvidia_gpu_count {
        for cuvid in [false, true] {
            if (cuvid && !has_cuvid) || (!cuvid && !has_native_h264) {
                continue;
            }
            let device = H264HardwareDecoderDevice::Nvdec {
                cuda_ordinal: ordinal as u32,
                cuvid,
            };
            match probe_ffmpeg_decoder(&device, width, height, &bitstream) {
                Ok(()) => return Ok(device),
                Err(reason) => failures.push(format!(
                    "NVDEC cuda:{ordinal}{}: {reason}",
                    if cuvid { " (cuvid)" } else { "" }
                )),
            }
        }
    }

    if has_vulkan_hwaccel {
        match super::vulkan_hardware_device_indices() {
            Ok(device_indices) => {
                for physical_device_index in device_indices {
                    let device = H264HardwareDecoderDevice::VulkanVideo {
                        physical_device_index,
                    };
                    match probe_ffmpeg_decoder(&device, width, height, &bitstream) {
                        Ok(()) => return Ok(device),
                        Err(reason) => failures.push(format!(
                            "Vulkan Video device {physical_device_index}: {reason}"
                        )),
                    }
                }
            }
            Err(reason) => failures.push(format!("Vulkan Video device probe: {reason}")),
        }
    }

    if has_qsv {
        for render_node in drm_render_nodes() {
            let device = H264HardwareDecoderDevice::Qsv {
                render_node: render_node.clone(),
            };
            match probe_ffmpeg_decoder(&device, width, height, &bitstream) {
                Ok(()) => return Ok(device),
                Err(reason) => failures.push(format!(
                    "Intel Quick Sync {}: {reason}",
                    render_node.display()
                )),
            }
        }
    }

    for render_node in drm_render_nodes() {
        let Some(path) = render_node.to_str() else {
            continue;
        };
        let va_info_args = ["--display", "drm", "--device", path];
        match run_bounded_command("vainfo", &va_info_args) {
            Ok(output) if output.status.success() => {
                let text = command_output_text(&output);
                let (_, decode_profiles) = parse_vaapi_h264_profiles(&text);
                if decode_profiles.is_empty() {
                    failures.push(format!(
                        "VA-API {} has no advertised H.264 decode profile",
                        render_node.display()
                    ));
                    continue;
                }
            }
            Ok(output) => {
                failures.push(format!(
                    "VA-API {} did not initialize: {}",
                    render_node.display(),
                    command_output_text(&output)
                ));
                continue;
            }
            Err(reason) => {
                failures.push(format!(
                    "VA-API {} could not be probed: {reason}",
                    render_node.display()
                ));
                continue;
            }
        }
        if !has_native_h264 {
            failures.push(format!(
                "VA-API {} advertises H.264 decode, but FFmpeg has no native h264 decoder",
                render_node.display()
            ));
            continue;
        }

        let device = H264HardwareDecoderDevice::Vaapi { render_node };
        match probe_ffmpeg_decoder(&device, width, height, &bitstream) {
            Ok(()) => return Ok(device),
            Err(reason) => failures.push(format!("VA-API: {reason}")),
        }
    }

    if failures.is_empty() {
        failures.push("no NVIDIA device or DRM render node is available".into());
    }
    Err(format!(
        "no usable Linux H.264 hardware decoder was found: {}",
        failures.join("; ")
    ))
}

fn ffmpeg_h264_decoder_names() -> Result<Vec<String>, String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", "-decoders"])?;
    if !output.status.success() {
        return Err(format!(
            "could not enumerate FFmpeg decoders: {}",
            command_output_text(&output)
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let listing = format!("{stdout}\n{stderr}");
    Ok(parse_ffmpeg_decoder_names(&listing))
}

fn ffmpeg_h264_encoder_names() -> Result<Vec<String>, String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", "-encoders"])?;
    if !output.status.success() {
        return Err(format!(
            "could not enumerate FFmpeg encoders: {}",
            command_output_text(&output)
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(parse_ffmpeg_h264_codec_names(&format!(
        "{stdout}\n{stderr}"
    )))
}

fn ffmpeg_h264_hwaccel_names() -> Result<Vec<String>, String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", "-hwaccels"])?;
    if !output.status.success() {
        return Err(format!(
            "could not enumerate FFmpeg hardware accelerators: {}",
            command_output_text(&output)
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(parse_ffmpeg_hwaccel_names(&format!("{stdout}\n{stderr}")))
}

fn parse_ffmpeg_h264_codec_names(listing: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in listing.lines() {
        let mut fields = line.split_whitespace();
        let Some(flags) = fields.next() else {
            continue;
        };
        let Some(name) = fields.next() else {
            continue;
        };
        if flags.len() == 6
            && flags.as_bytes().first() == Some(&b'V')
            && name.contains("h264")
            && !names.iter().any(|existing| existing == name)
        {
            names.push(name.to_owned());
        }
    }
    names
}

fn parse_ffmpeg_hwaccel_names(listing: &str) -> Vec<String> {
    listing
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "Hardware acceleration methods:")
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_ffmpeg_decoder_names(listing: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in listing.lines() {
        let mut fields = line.split_whitespace();
        let Some(flags) = fields.next() else {
            continue;
        };
        let Some(name) = fields.next() else {
            continue;
        };
        if flags.len() == 6
            && flags.as_bytes().first() == Some(&b'V')
            && name.contains("h264")
            && !names.iter().any(|existing| existing == name)
        {
            names.push(name.to_owned());
        }
    }
    names
}

fn make_h264_decoder_probe_frame() -> Result<Vec<u8>, String> {
    let width = 64;
    let height = 48;
    let y = vec![96_u8; width * height];
    let u = vec![128_u8; width * height / 4];
    let v = vec![128_u8; width * height / 4];
    let source = YUVSlices::new((&y, &u, &v), (width, height), (width, width / 2, width / 2));
    let mut encoder = Encoder::with_api_config(
        OpenH264API::from_source(),
        EncoderConfig::new()
            .bitrate(BitRate::from_bps(128_000))
            .max_frame_rate(FrameRate::from_hz(30.0))
            .profile(Profile::Baseline)
            .intra_frame_period(IntraFramePeriod::from_num_frames(1)),
    )
    .map_err(|error| format!("could not create H.264 decoder probe frame: {error}"))?;
    let encoded = encoder
        .encode(&source)
        .map_err(|error| format!("could not encode H.264 decoder probe frame: {error}"))?;
    let mut bitstream = Vec::new();
    encoded.write_vec(&mut bitstream);
    if bitstream.is_empty() {
        return Err("OpenH264 returned an empty decoder probe frame".into());
    }
    Ok(bitstream)
}

fn probe_ffmpeg_decoder(
    device: &H264HardwareDecoderDevice,
    width: u32,
    height: u32,
    bitstream: &[u8],
) -> Result<(), String> {
    let arguments = ffmpeg_decoder_arguments(device, width, height, true);
    let references = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    let (status, output, stderr) = run_bounded_ffmpeg_decode(&references, bitstream)?;
    if !status.success() {
        return Err(short_diagnostic(&stderr));
    }
    let expected = width as usize * height as usize * 3 / 2;
    if output.len() != expected {
        return Err(format!(
            "FFmpeg produced {} NV12 bytes for a {width}x{height} H.264 frame; expected {expected}",
            output.len()
        ));
    }
    Ok(())
}

fn ffmpeg_decoder_arguments(
    device: &H264HardwareDecoderDevice,
    _width: u32,
    _height: u32,
    probe: bool,
) -> Vec<String> {
    let mut args = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
    ];
    match device {
        H264HardwareDecoderDevice::Nvdec {
            cuda_ordinal,
            cuvid: false,
        } => {
            let name = "superiorteams_nvdec";
            args.extend([
                "-init_hw_device".into(),
                format!("cuda={name}:{cuda_ordinal}"),
                "-hwaccel".into(),
                "cuda".into(),
                "-hwaccel_device".into(),
                name.into(),
                "-hwaccel_output_format".into(),
                "cuda".into(),
            ]);
        }
        H264HardwareDecoderDevice::Nvdec {
            cuda_ordinal,
            cuvid: true,
        } => {
            args.extend([
                "-c:v".into(),
                "h264_cuvid".into(),
                "-gpu".into(),
                cuda_ordinal.to_string(),
            ]);
        }
        H264HardwareDecoderDevice::VulkanVideo {
            physical_device_index,
        } => {
            let name = "superiorteams_vulkan";
            args.extend([
                "-init_hw_device".into(),
                format!("vulkan={name}:{physical_device_index}"),
                "-hwaccel".into(),
                "vulkan".into(),
                "-hwaccel_device".into(),
                name.into(),
                "-hwaccel_output_format".into(),
                "vulkan".into(),
            ]);
        }
        H264HardwareDecoderDevice::Qsv { render_node } => {
            let name = "superiorteams_qsv";
            args.extend([
                "-init_hw_device".into(),
                format!("qsv={name},child_device={}", render_node.display()),
                "-hwaccel".into(),
                "qsv".into(),
                "-hwaccel_device".into(),
                name.into(),
                "-hwaccel_output_format".into(),
                "qsv".into(),
            ]);
        }
        H264HardwareDecoderDevice::Vaapi { render_node } => {
            let name = "superiorteams_vaapi";
            args.extend([
                "-init_hw_device".into(),
                format!("vaapi={name}:{}", render_node.display()),
                "-hwaccel".into(),
                "vaapi".into(),
                "-hwaccel_device".into(),
                name.into(),
                "-hwaccel_output_format".into(),
                "vaapi".into(),
            ]);
        }
    }
    args.extend([
        "-f".into(),
        "h264".into(),
        "-i".into(),
        "pipe:0".into(),
        "-vf".into(),
        "hwdownload,format=nv12".into(),
        "-pix_fmt".into(),
        "nv12".into(),
        "-threads".into(),
        "1".into(),
    ]);
    if probe {
        args.extend([
            "-frames:v".into(),
            "1".into(),
            "-f".into(),
            "rawvideo".into(),
            "pipe:1".into(),
        ]);
    } else {
        args.extend([
            "-fps_mode".into(),
            "passthrough".into(),
            "-f".into(),
            "rawvideo".into(),
            "pipe:1".into(),
        ]);
    }
    args
}

fn run_bounded_ffmpeg_decode(
    args: &[&str],
    bitstream: &[u8],
) -> Result<(std::process::ExitStatus, Vec<u8>, String), String> {
    let mut child = Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start FFmpeg decoder probe: {error}"))?;
    let Some(mut stdin) = child.stdin.take() else {
        stop_child(&mut child);
        return Err("FFmpeg decoder probe stdin was not created".into());
    };
    let Some(stdout) = child.stdout.take() else {
        stop_child(&mut child);
        return Err("FFmpeg decoder probe stdout was not created".into());
    };
    let Some(stderr) = child.stderr.take() else {
        stop_child(&mut child);
        return Err("FFmpeg decoder probe stderr was not created".into());
    };
    let stdout_thread = thread::Builder::new()
        .name("superiorteams-ffmpeg-decoder-probe-output".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let mut reader = stdout;
            let _ = reader.read_to_end(&mut bytes);
            bytes
        })
        .map_err(|error| {
            stop_child(&mut child);
            format!("could not start FFmpeg decoder probe output reader: {error}")
        })?;
    let stderr_thread = match thread::Builder::new()
        .name("superiorteams-ffmpeg-decoder-probe-stderr".into())
        .spawn(move || {
            let mut text = String::new();
            let mut reader = stderr;
            let _ = reader.read_to_string(&mut text);
            text
        }) {
        Ok(thread) => thread,
        Err(error) => {
            stop_child(&mut child);
            let _ = stdout_thread.join();
            return Err(format!(
                "could not start FFmpeg decoder probe stderr reader: {error}"
            ));
        }
    };
    if let Err(error) = stdin.write_all(bitstream) {
        stop_child(&mut child);
        let _ = stdout_thread.join();
        let _ = stderr_thread.join();
        return Err(format!(
            "could not submit H.264 decoder probe frame: {error}"
        ));
    }
    drop(stdin);

    let deadline = Instant::now() + CODEC_PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                stop_child(&mut child);
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err("FFmpeg hardware decoder probe exceeded its 3 second timeout".into());
            }
            Err(error) => {
                stop_child(&mut child);
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(format!("could not poll FFmpeg decoder probe: {error}"));
            }
        }
    };
    let output = stdout_thread
        .join()
        .map_err(|_| "FFmpeg decoder probe output reader panicked".to_owned())?;
    let stderr = stderr_thread
        .join()
        .map_err(|_| "FFmpeg decoder probe stderr reader panicked".to_owned())?;
    Ok((status, output, stderr))
}

fn short_diagnostic(text: &str) -> String {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    let actionable_line = lines.iter().copied().find(|line| {
        let lowercase = line.to_ascii_lowercase();
        [
            "error",
            "failed",
            "unsupported",
            "not supported",
            "does not support",
        ]
        .iter()
        .any(|marker| lowercase.contains(marker))
    });
    let line = actionable_line
        .or_else(|| {
            lines
                .iter()
                .copied()
                .find(|line| !line.to_ascii_lowercase().contains("libva"))
        })
        .or_else(|| lines.first().copied());
    let Some(line) = line else {
        return "FFmpeg did not open a hardware H.264 decode session".into();
    };
    line.chars().take(256).collect()
}

fn probe_ffmpeg_encoder(
    device: &H264HardwareEncoderDevice,
    config: VideoEncoderConfig,
) -> Result<(), String> {
    let arguments = ffmpeg_encoder_arguments(device, config, EncoderInput::Synthetic, true);
    let references = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    let output = run_bounded_command("ffmpeg", &references).map_err(|error| {
        format!(
            "FFmpeg probe failed within {}s: {error}",
            CODEC_PROBE_TIMEOUT.as_secs()
        )
    })?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.trim().is_empty() {
            Err(short_diagnostic(&command_output_text(&output)))
        } else {
            Err(short_diagnostic(&stderr))
        }
    }
}

#[derive(Clone, Copy)]
enum EncoderInput {
    Synthetic,
    RawPipe,
}

fn ffmpeg_encoder_arguments(
    device: &H264HardwareEncoderDevice,
    config: VideoEncoderConfig,
    input: EncoderInput,
    probe: bool,
) -> Vec<String> {
    let mut args = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
    ];
    match device {
        H264HardwareEncoderDevice::Nvenc { cuda_ordinal } => {
            let name = "superiorteams_nvenc";
            args.extend([
                "-init_hw_device".into(),
                format!("cuda={name}:{cuda_ordinal}"),
                "-filter_hw_device".into(),
                name.into(),
            ]);
        }
        H264HardwareEncoderDevice::Vaapi { render_node, .. } => {
            let name = "superiorteams_vaapi";
            args.extend([
                "-init_hw_device".into(),
                format!("vaapi={name}:{}", render_node.display()),
                "-filter_hw_device".into(),
                name.into(),
            ]);
        }
        H264HardwareEncoderDevice::Qsv { render_node } => {
            let name = "superiorteams_qsv";
            args.extend([
                "-init_hw_device".into(),
                format!("qsv={name},child_device={}", render_node.display()),
                "-filter_hw_device".into(),
                name.into(),
            ]);
        }
        H264HardwareEncoderDevice::VulkanVideo {
            physical_device_index,
        } => {
            let name = "superiorteams_vulkan";
            args.extend([
                "-init_hw_device".into(),
                format!("vulkan={name}:{physical_device_index}"),
                "-filter_hw_device".into(),
                name.into(),
            ]);
        }
    }

    match input {
        EncoderInput::Synthetic => {
            args.extend([
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!(
                    "testsrc2=size={}x{}:rate={}/{}",
                    config.width,
                    config.height,
                    config.frame_rate_numerator,
                    config.frame_rate_denominator
                ),
                "-frames:v".into(),
                "2".into(),
            ]);
        }
        EncoderInput::RawPipe => {
            args.extend([
                "-f".into(),
                "rawvideo".into(),
                "-pixel_format".into(),
                "nv12".into(),
                "-video_size".into(),
                format!("{}x{}", config.width, config.height),
                "-framerate".into(),
                format!(
                    "{}/{}",
                    config.frame_rate_numerator, config.frame_rate_denominator
                ),
                "-i".into(),
                "pipe:0".into(),
            ]);
        }
    }

    let (encoder, profile) = match device {
        H264HardwareEncoderDevice::Nvenc { .. } => {
            let profile = match config.profile {
                VideoCodecProfile::H264Baseline => "baseline",
                VideoCodecProfile::H264Main => "main",
                VideoCodecProfile::H264High => "high",
                _ => "baseline",
            };
            ("h264_nvenc", profile)
        }
        H264HardwareEncoderDevice::Vaapi { .. } => {
            let profile = match config.profile {
                VideoCodecProfile::H264Baseline => "constrained_baseline",
                VideoCodecProfile::H264Main => "main",
                VideoCodecProfile::H264High => "high",
                _ => "constrained_baseline",
            };
            ("h264_vaapi", profile)
        }
        H264HardwareEncoderDevice::Qsv { .. } => {
            let profile = match config.profile {
                VideoCodecProfile::H264Baseline => "baseline",
                VideoCodecProfile::H264Main => "main",
                VideoCodecProfile::H264High => "high",
                _ => "baseline",
            };
            ("h264_qsv", profile)
        }
        H264HardwareEncoderDevice::VulkanVideo { .. } => {
            let profile = match config.profile {
                VideoCodecProfile::H264Baseline => "constrained_baseline",
                VideoCodecProfile::H264Main => "main",
                VideoCodecProfile::H264High => "high",
                _ => "constrained_baseline",
            };
            ("h264_vulkan", profile)
        }
    };
    let video_filter = match (device, input) {
        (H264HardwareEncoderDevice::Nvenc { .. }, EncoderInput::Synthetic) => {
            "format=nv12,hwupload"
        }
        (H264HardwareEncoderDevice::Nvenc { .. }, EncoderInput::RawPipe) => "hwupload",
        (H264HardwareEncoderDevice::Vaapi { .. }, EncoderInput::Synthetic) => {
            "format=nv12,hwupload"
        }
        (H264HardwareEncoderDevice::Vaapi { .. }, EncoderInput::RawPipe) => "hwupload",
        (H264HardwareEncoderDevice::Qsv { .. }, EncoderInput::Synthetic) => {
            "format=nv12,hwupload=extra_hw_frames=64"
        }
        (H264HardwareEncoderDevice::Qsv { .. }, EncoderInput::RawPipe) => {
            "hwupload=extra_hw_frames=64"
        }
        (H264HardwareEncoderDevice::VulkanVideo { .. }, EncoderInput::Synthetic) => {
            "format=nv12,hwupload"
        }
        (H264HardwareEncoderDevice::VulkanVideo { .. }, EncoderInput::RawPipe) => "hwupload",
    };
    args.extend([
        "-vf".into(),
        video_filter.into(),
        "-an".into(),
        "-c:v".into(),
        encoder.into(),
        "-profile:v".into(),
        profile.into(),
    ]);
    if matches!(device, H264HardwareEncoderDevice::Vaapi { cqp: true, .. }) {
        // Free Intel iHD drivers often advertise only CQP for low-power H.264 encode.
        args.extend(["-rc_mode".into(), "CQP".into(), "-qp".into(), "24".into()]);
    } else {
        args.extend(["-b:v".into(), config.target_bitrate_bps.to_string()]);
    }
    args.extend([
        "-g".into(),
        config.keyframe_interval.to_string(),
        "-bf".into(),
        "0".into(),
        "-aud".into(),
        "1".into(),
        "-bsf:v".into(),
        "dump_extra=freq=keyframe".into(),
        "-flush_packets".into(),
        "1".into(),
    ]);
    match device {
        H264HardwareEncoderDevice::Nvenc { .. } => args.extend([
            "-preset".into(),
            "p4".into(),
            "-tune".into(),
            "ll".into(),
            "-zerolatency".into(),
            "1".into(),
            "-delay".into(),
            "0".into(),
        ]),
        H264HardwareEncoderDevice::Qsv { .. } => args.extend([
            "-preset".into(),
            "veryfast".into(),
            "-async_depth".into(),
            "1".into(),
            "-look_ahead".into(),
            "0".into(),
        ]),
        H264HardwareEncoderDevice::Vaapi { .. } | H264HardwareEncoderDevice::VulkanVideo { .. } => {
            args.extend(["-async_depth".into(), "1".into()])
        }
    }
    if probe {
        args.extend(["-f".into(), "null".into(), "-".into()]);
    } else {
        args.extend(["-f".into(), "h264".into(), "pipe:1".into()]);
    }
    args
}

pub(super) struct FfmpegH264Encoder {
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    output_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<String>>,
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<H264HardwareEncoderMetrics>,
    finished: bool,
}

impl FfmpegH264Encoder {
    pub(super) fn open(
        device: &H264HardwareEncoderDevice,
        config: VideoEncoderConfig,
        packet_queue: Arc<EncodedVideoPacketQueue>,
        stream_config: Arc<Mutex<Option<Arc<EncodedVideoStreamConfig>>>>,
        metrics: Arc<H264HardwareEncoderMetrics>,
    ) -> Result<Self, String> {
        let arguments = ffmpeg_encoder_arguments(device, config, EncoderInput::RawPipe, false);
        let mut child = Command::new("ffmpeg")
            .args(arguments.iter().map(String::as_str))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start FFmpeg H.264 hardware encoder: {error}"))?;
        let Some(stdin) = child.stdin.take() else {
            stop_child(&mut child);
            return Err("FFmpeg encoder stdin was not created".into());
        };
        let Some(stdout) = child.stdout.take() else {
            stop_child(&mut child);
            return Err("FFmpeg encoder stdout was not created".into());
        };
        let Some(stderr) = child.stderr.take() else {
            stop_child(&mut child);
            return Err("FFmpeg encoder stderr was not created".into());
        };
        let metadata_capacity = packet_queue.metrics().capacity.saturating_add(4).max(4);
        let metadata = Arc::new(ArrayQueue::new(metadata_capacity));
        let terminal_error = Arc::new(Mutex::new(None));
        let output_thread = match spawn_ffmpeg_h264_reader(
            stdout,
            H264ReaderContext {
                metadata: Arc::clone(&metadata),
                packet_queue: Arc::clone(&packet_queue),
                stream_config: Arc::clone(&stream_config),
                terminal_error: Arc::clone(&terminal_error),
                metrics: Arc::clone(&metrics),
                config,
                max_packet_bytes: packet_queue.metrics().max_packet_bytes,
            },
        ) {
            Ok(thread) => thread,
            Err(error) => {
                stop_child(&mut child);
                return Err(error);
            }
        };
        let stderr_thread = match thread::Builder::new()
            .name("superiorteams-ffmpeg-encoder-stderr".into())
            .spawn(move || {
                let mut text = String::new();
                let mut reader = stderr;
                let _ = reader.read_to_string(&mut text);
                text
            }) {
            Ok(thread) => thread,
            Err(error) => {
                stop_child(&mut child);
                let _ = output_thread.join();
                return Err(format!("could not start FFmpeg stderr reader: {error}"));
            }
        };
        Ok(Self {
            stdin: Some(stdin),
            child: Some(child),
            output_thread: Some(output_thread),
            stderr_thread: Some(stderr_thread),
            metadata,
            terminal_error,
            metrics,
            finished: false,
        })
    }

    pub(super) fn submit(
        &mut self,
        nv12: &[u8],
        metadata: EncodedVideoPacketMetadata,
    ) -> Result<(), String> {
        if self.finished {
            return Err("FFmpeg H.264 encoder has already finished".into());
        }
        if let Some(error) = self.terminal_error.lock().ok().and_then(|e| e.clone()) {
            return Err(error);
        }
        if self.stdin.is_none() {
            return Err("FFmpeg H.264 encoder input is closed".into());
        }
        self.metadata
            .push(metadata)
            .map_err(|_| "FFmpeg H.264 encoder metadata queue is full".to_owned())?;
        let write_result = {
            let stdin = self
                .stdin
                .as_mut()
                .ok_or_else(|| "FFmpeg H.264 encoder input is closed".to_owned())?;
            stdin.write_all(nv12)
        };
        if let Err(error) = write_result {
            let detail = self.failed_submission_detail(&error);
            if let Ok(mut terminal) = self.terminal_error.lock() {
                *terminal = Some(detail.clone());
            }
            return Err(detail);
        }
        self.metrics
            .input_bytes_written
            .fetch_add(nv12.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn failed_submission_detail(&mut self, write_error: &io::Error) -> String {
        // A broken pipe usually means FFmpeg already exited. Reap it before
        // joining stderr so the fallback reason includes the driver's actual
        // diagnostic instead of hiding it behind the generic EPIPE.
        let deadline = Instant::now() + Duration::from_millis(250);
        let mut status = None;
        let mut wait_error = None;
        if let Some(child) = self.child.as_mut() {
            loop {
                match child.try_wait() {
                    Ok(Some(exit)) => {
                        status = Some(exit);
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Ok(None) => {
                        let _ = child.kill();
                        status = child.wait().ok();
                        break;
                    }
                    Err(error) => {
                        wait_error = Some(error.to_string());
                        stop_child(child);
                        status = child.try_wait().ok().flatten();
                        break;
                    }
                }
            }
        }

        let stderr = self
            .stderr_thread
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let mut detail = format!("could not submit NV12 frame to FFmpeg: {write_error}");
        if let Some(status) = status {
            detail.push_str(&format!("; FFmpeg hardware encoder exited with {status}"));
        }
        if let Some(error) = wait_error {
            detail.push_str(&format!(
                "; could not reap FFmpeg hardware encoder: {error}"
            ));
        }
        let stderr = stderr.trim();
        if !stderr.is_empty() {
            let diagnostic: String = stderr.chars().take(512).collect();
            detail.push_str(&format!("; FFmpeg stderr: {diagnostic}"));
        }
        detail
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.stdin.take();
        let deadline = Instant::now() + PROCESS_FINISH_TIMEOUT;
        let mut status = None;
        let mut wait_error = None;
        if let Some(child) = self.child.as_mut() {
            loop {
                match child.try_wait() {
                    Ok(Some(exit)) => {
                        status = Some(exit);
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Ok(None) => {
                        let _ = child.kill();
                        status = child.wait().ok();
                        break;
                    }
                    Err(error) => {
                        stop_child(child);
                        wait_error = Some(format!("could not wait for FFmpeg encoder: {error}"));
                        break;
                    }
                }
            }
        }
        let output_panicked = self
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
        if output_panicked {
            return Err("FFmpeg H.264 output reader panicked".into());
        }
        if let Some(error) = self
            .terminal_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
        {
            return Err(error);
        }
        if let Some(status) = status.filter(|status| !status.success()) {
            return Err(format!(
                "FFmpeg H.264 hardware encoder exited with {status}: {}",
                stderr.trim()
            ));
        }
        Ok(())
    }
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for FfmpegH264Encoder {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.stdin.take();
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(reader) = self.output_thread.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_thread.take() {
            let _ = reader.join();
        }
    }
}

pub(super) struct FfmpegH264Decoder {
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    output_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<String>>,
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<H264HardwareDecoderMetrics>,
    finished: bool,
}

impl FfmpegH264Decoder {
    pub(super) fn open(
        device: &H264HardwareDecoderDevice,
        stream_config: &EncodedVideoStreamConfig,
        frames: Arc<ArrayQueue<VideoFrame>>,
        metrics: Arc<H264HardwareDecoderMetrics>,
    ) -> Result<Self, String> {
        let width = stream_config.width();
        let height = stream_config.height();
        let arguments = ffmpeg_decoder_arguments(device, width, height, false);
        let mut child = Command::new("ffmpeg")
            .args(arguments.iter().map(String::as_str))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start FFmpeg H.264 hardware decoder: {error}"))?;
        let Some(stdin) = child.stdin.take() else {
            stop_child(&mut child);
            return Err("FFmpeg decoder stdin was not created".into());
        };
        let Some(stdout) = child.stdout.take() else {
            stop_child(&mut child);
            return Err("FFmpeg decoder stdout was not created".into());
        };
        let Some(stderr) = child.stderr.take() else {
            stop_child(&mut child);
            return Err("FFmpeg decoder stderr was not created".into());
        };
        let metadata = Arc::new(ArrayQueue::new(frames.capacity().saturating_add(8).max(8)));
        let terminal_error = Arc::new(Mutex::new(None));
        let output_thread = match spawn_ffmpeg_h264_decoder_reader(
            stdout,
            H264DecoderReaderContext {
                metadata: Arc::clone(&metadata),
                frames,
                terminal_error: Arc::clone(&terminal_error),
                metrics: Arc::clone(&metrics),
                width,
                height,
            },
        ) {
            Ok(thread) => thread,
            Err(error) => {
                stop_child(&mut child);
                return Err(error);
            }
        };
        let stderr_thread = match thread::Builder::new()
            .name("superiorteams-ffmpeg-decoder-stderr".into())
            .spawn(move || {
                let mut text = String::new();
                let mut reader = stderr;
                let _ = reader.read_to_string(&mut text);
                text
            }) {
            Ok(thread) => thread,
            Err(error) => {
                stop_child(&mut child);
                let _ = output_thread.join();
                return Err(format!(
                    "could not start FFmpeg decoder stderr reader: {error}"
                ));
            }
        };

        let mut decoder = Self {
            stdin: Some(stdin),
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
                format!("could not submit H.264 parameter set to decoder: {error}")
            })?;
        }
        Ok(decoder)
    }

    pub(super) fn submit(
        &mut self,
        annex_b: &[u8],
        metadata: EncodedVideoPacketMetadata,
    ) -> Result<(), String> {
        if self.finished {
            return Err("FFmpeg H.264 decoder has already finished".into());
        }
        if let Some(error) = self
            .terminal_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
        {
            return Err(error);
        }
        self.metadata
            .push(metadata)
            .map_err(|_| "FFmpeg H.264 decoder metadata queue is full".to_owned())?;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "FFmpeg H.264 decoder input is closed".to_owned())?;
        if let Err(error) = stdin.write_all(annex_b) {
            let detail = format!("could not submit Annex-B packet to FFmpeg decoder: {error}");
            if let Ok(mut terminal) = self.terminal_error.lock() {
                *terminal = Some(detail.clone());
            }
            return Err(detail);
        }
        self.metrics
            .input_bytes_written
            .fetch_add(annex_b.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn write_annex_b_nal(&mut self, nal: &[u8]) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "FFmpeg H.264 decoder input is closed".to_owned())?;
        stdin
            .write_all(&[0, 0, 0, 1])
            .and_then(|()| stdin.write_all(nal))
            .map_err(|error| error.to_string())
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.stdin.take();
        let deadline = Instant::now() + PROCESS_FINISH_TIMEOUT;
        let mut status = None;
        let mut wait_error = None;
        if let Some(child) = self.child.as_mut() {
            loop {
                match child.try_wait() {
                    Ok(Some(exit)) => {
                        status = Some(exit);
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Ok(None) => {
                        let _ = child.kill();
                        status = child.wait().ok();
                        break;
                    }
                    Err(error) => {
                        stop_child(child);
                        wait_error = Some(format!("could not wait for FFmpeg decoder: {error}"));
                        break;
                    }
                }
            }
        }
        let output_panicked = self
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
        if output_panicked {
            return Err("FFmpeg H.264 decoder output reader panicked".into());
        }
        if let Some(error) = self
            .terminal_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
        {
            return Err(error);
        }
        if let Some(status) = status.filter(|status| !status.success()) {
            return Err(format!(
                "FFmpeg H.264 hardware decoder exited with {status}: {}",
                short_diagnostic(&stderr)
            ));
        }
        Ok(())
    }
}

impl Drop for FfmpegH264Decoder {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.stdin.take();
        if let Some(child) = self.child.as_mut() {
            stop_child(child);
        }
        if let Some(reader) = self.output_thread.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_thread.take() {
            let _ = reader.join();
        }
    }
}

struct H264DecoderReaderContext {
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    frames: Arc<ArrayQueue<VideoFrame>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<H264HardwareDecoderMetrics>,
    width: u32,
    height: u32,
}

fn spawn_ffmpeg_h264_decoder_reader(
    stdout: ChildStdout,
    context: H264DecoderReaderContext,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("superiorteams-ffmpeg-h264-decoder-reader".into())
        .spawn(move || {
            let result = read_ffmpeg_h264_decoded_frames(
                stdout,
                &context.metadata,
                &context.frames,
                &context.metrics,
                context.width,
                context.height,
            );
            if let Err(error) = result
                && let Ok(mut terminal) = context.terminal_error.lock()
            {
                *terminal = Some(error);
            }
        })
        .map_err(|error| format!("could not start FFmpeg decoder output reader: {error}"))
}

fn read_ffmpeg_h264_decoded_frames(
    mut stdout: ChildStdout,
    metadata: &ArrayQueue<EncodedVideoPacketMetadata>,
    frames: &ArrayQueue<VideoFrame>,
    metrics: &H264HardwareDecoderMetrics,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let width_usize = width as usize;
    let height_usize = height as usize;
    let luma_bytes = width_usize
        .checked_mul(height_usize)
        .ok_or_else(|| "decoded H.264 dimensions overflow".to_owned())?;
    let frame_bytes = luma_bytes
        .checked_add(luma_bytes / 2)
        .ok_or_else(|| "decoded H.264 frame size overflow".to_owned())?;
    let mut storage = vec![0_u8; frame_bytes];
    loop {
        let first = stdout
            .read(&mut storage[..1])
            .map_err(|error| format!("could not read FFmpeg decoded frame: {error}"))?;
        if first == 0 {
            break;
        }
        stdout
            .read_exact(&mut storage[1..])
            .map_err(|error| format!("FFmpeg emitted a truncated NV12 frame: {error}"))?;
        let frame_metadata = metadata
            .pop()
            .ok_or_else(|| "FFmpeg decoded an H.264 frame without packet metadata".to_owned())?;
        let frame = VideoFrame::from_cpu(
            VideoFrameMetadata {
                sequence: frame_metadata.sequence,
                timestamp_ns: frame_metadata.timestamp_ns,
                clock_domain: TimestampClockDomain::Unknown,
                format: VideoFormat {
                    pixel_format: PixelFormat::Nv12,
                    width,
                    height,
                    planes: vec![
                        VideoPlaneLayout {
                            offset: Some(0),
                            row_stride: width_usize,
                            rows: height_usize,
                        },
                        VideoPlaneLayout {
                            offset: Some(luma_bytes),
                            row_stride: width_usize,
                            rows: height_usize / 2,
                        },
                    ],
                    colorimetry: Colorimetry::default(),
                    bit_depth: 8,
                },
            },
            Arc::<[u8]>::from(std::mem::take(&mut storage)),
        )
        .map_err(|error| format!("could not create decoded H.264 NV12 frame: {error}"))?;
        match frames.push(frame) {
            Ok(()) => {
                metrics.frames_output.fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                metrics.frames_dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
        metrics
            .output_bytes_copied
            .fetch_add(frame_bytes as u64, Ordering::Relaxed);
        storage = vec![0_u8; frame_bytes];
    }
    if !metadata.is_empty() {
        return Err(format!(
            "FFmpeg decoder stopped with {} packet metadata entries pending",
            metadata.len()
        ));
    }
    Ok(())
}

struct H264ReaderContext {
    metadata: Arc<ArrayQueue<EncodedVideoPacketMetadata>>,
    packet_queue: Arc<EncodedVideoPacketQueue>,
    stream_config: Arc<Mutex<Option<Arc<EncodedVideoStreamConfig>>>>,
    terminal_error: Arc<Mutex<Option<String>>>,
    metrics: Arc<H264HardwareEncoderMetrics>,
    config: VideoEncoderConfig,
    max_packet_bytes: usize,
}

fn spawn_ffmpeg_h264_reader(
    stdout: ChildStdout,
    context: H264ReaderContext,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("superiorteams-ffmpeg-h264-reader".into())
        .spawn(move || {
            let result = read_ffmpeg_h264_output(
                stdout,
                &context.metadata,
                &context.packet_queue,
                &context.stream_config,
                &context.metrics,
                context.config,
                context.max_packet_bytes,
            );
            if let Err(error) = result
                && let Ok(mut terminal) = context.terminal_error.lock()
            {
                *terminal = Some(error);
            }
        })
        .map_err(|error| format!("could not start FFmpeg H.264 output reader: {error}"))
}

fn read_ffmpeg_h264_output(
    mut stdout: ChildStdout,
    metadata: &ArrayQueue<EncodedVideoPacketMetadata>,
    packet_queue: &EncodedVideoPacketQueue,
    stream_config: &Mutex<Option<Arc<EncodedVideoStreamConfig>>>,
    metrics: &H264HardwareEncoderMetrics,
    config: VideoEncoderConfig,
    max_packet_bytes: usize,
) -> Result<(), String> {
    let mut parser = AnnexBAccessUnitParser::default();
    let mut chunk = vec![0_u8; ANNEX_B_READ_CHUNK];
    loop {
        let bytes_read = stdout
            .read(&mut chunk)
            .map_err(|error| format!("could not read FFmpeg H.264 output: {error}"))?;
        if bytes_read == 0 {
            break;
        }
        parser.push(&chunk[..bytes_read], |nals| {
            publish_hardware_access_unit(
                nals,
                metadata,
                packet_queue,
                stream_config,
                metrics,
                config,
                max_packet_bytes,
            )
        })?;
    }
    parser.finish(|nals| {
        publish_hardware_access_unit(
            nals,
            metadata,
            packet_queue,
            stream_config,
            metrics,
            config,
            max_packet_bytes,
        )
    })
}

fn publish_hardware_access_unit(
    nals: Vec<Vec<u8>>,
    metadata: &ArrayQueue<EncodedVideoPacketMetadata>,
    packet_queue: &EncodedVideoPacketQueue,
    stream_config: &Mutex<Option<Arc<EncodedVideoStreamConfig>>>,
    metrics: &H264HardwareEncoderMetrics,
    config: VideoEncoderConfig,
    max_packet_bytes: usize,
) -> Result<(), String> {
    let frame_metadata = metadata
        .pop()
        .ok_or_else(|| "FFmpeg emitted an H.264 access unit without a matching frame".to_owned())?;
    let mut parameter_sets = Vec::new();
    let keyframe = nals
        .iter()
        .any(|nal| nal.first().is_some_and(|header| header & 0x1f == 5));
    let mut packet_bytes = Vec::new();
    for nal in &nals {
        let nal_type = nal.first().map(|header| header & 0x1f).unwrap_or(0);
        if matches!(nal_type, 7 | 8) {
            parameter_sets.push(nal.clone());
        }
        let length = u32::try_from(nal.len())
            .map_err(|_| "FFmpeg emitted an H.264 NAL larger than 4 GiB".to_owned())?;
        packet_bytes.extend_from_slice(&length.to_be_bytes());
        packet_bytes.extend_from_slice(nal);
    }
    if packet_bytes.is_empty() {
        return Err("FFmpeg emitted an empty H.264 access unit".into());
    }
    if packet_bytes.len() > max_packet_bytes {
        metrics.frames_dropped.fetch_add(1, Ordering::Relaxed);
        return Err(format!(
            "FFmpeg H.264 packet has {} bytes, exceeding the configured {max_packet_bytes} byte limit",
            packet_bytes.len()
        ));
    }
    let has_sps = parameter_sets
        .iter()
        .any(|nal| nal.first().is_some_and(|header| header & 0x1f == 7));
    let has_pps = parameter_sets
        .iter()
        .any(|nal| nal.first().is_some_and(|header| header & 0x1f == 8));
    let mut configured = stream_config
        .lock()
        .map_err(|_| "FFmpeg H.264 stream configuration lock was poisoned".to_owned())?;
    if configured.is_none() && has_sps && has_pps {
        let created = EncodedVideoStreamConfig::new(
            VideoCodec::H264,
            config.width,
            config.height,
            4,
            parameter_sets,
        )
        .map_err(|error| format!("FFmpeg H.264 SPS/PPS were invalid: {error}"))?;
        *configured = Some(Arc::new(created));
    }
    if configured.is_none() {
        return Err("FFmpeg H.264 output did not include SPS/PPS for stream configuration".into());
    }
    drop(configured);
    let packet = EncodedVideoPacket::new(
        EncodedVideoPacketMetadata {
            keyframe: Some(keyframe),
            ..frame_metadata
        },
        packet_bytes,
    )
    .map_err(|error| format!("could not create FFmpeg H.264 packet: {error}"))?;
    metrics
        .packet_bytes_copied
        .fetch_add(packet.payload_len() as u64, Ordering::Relaxed);
    match packet_queue.try_push(packet) {
        Ok(()) => {
            metrics.frames_output.fetch_add(1, Ordering::Relaxed);
        }
        Err(_) => {
            metrics.frames_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[derive(Default)]
struct AnnexBAccessUnitParser {
    buffer: Vec<u8>,
    current_nals: Vec<Vec<u8>>,
    current_has_vcl: bool,
}

impl AnnexBAccessUnitParser {
    fn push(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(Vec<Vec<u8>>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.buffer.extend_from_slice(bytes);
        loop {
            let Some((first_start, first_prefix)) = find_annex_b_start_code(&self.buffer, 0) else {
                if self.buffer.len() > 4 && !self.buffer.iter().all(|byte| *byte == 0) {
                    return Err("FFmpeg H.264 output did not contain an Annex-B start code".into());
                }
                break;
            };
            if first_start > 0 {
                if self.buffer[..first_start].iter().any(|byte| *byte != 0) {
                    return Err("unexpected bytes precede the FFmpeg Annex-B stream".into());
                }
                self.buffer.drain(..first_start);
            }
            let Some((next_start, _)) = find_annex_b_start_code(&self.buffer, first_prefix) else {
                break;
            };
            let nal = trim_annex_b_trailing_zeros(self.buffer[first_prefix..next_start].to_vec());
            self.buffer.drain(..next_start);
            if !nal.is_empty() {
                self.push_nal(nal, &mut emit)?;
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        mut emit: impl FnMut(Vec<Vec<u8>>) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some((start, prefix)) = find_annex_b_start_code(&self.buffer, 0) {
            if start > 0 && self.buffer[..start].iter().any(|byte| *byte != 0) {
                return Err("unexpected trailing bytes precede the final Annex-B NAL".into());
            }
            let nal = trim_annex_b_trailing_zeros(self.buffer[prefix..].to_vec());
            if !nal.is_empty() {
                self.push_nal(nal, &mut emit)?;
            }
        } else if self.buffer.iter().any(|byte| *byte != 0) {
            return Err("truncated FFmpeg H.264 Annex-B output".into());
        }
        if self.current_has_vcl {
            emit(std::mem::take(&mut self.current_nals))?;
            self.current_has_vcl = false;
        }
        Ok(())
    }

    fn push_nal(
        &mut self,
        nal: Vec<u8>,
        emit: &mut impl FnMut(Vec<Vec<u8>>) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(header) = nal.first().copied() else {
            return Ok(());
        };
        let nal_type = header & 0x1f;
        let begins_new_picture = matches!(nal_type, 1 | 5)
            && self.current_has_vcl
            && h264_first_mb_in_slice(&nal) == Some(0);
        if (nal_type == 9 || begins_new_picture) && self.current_has_vcl {
            emit(std::mem::take(&mut self.current_nals))?;
            self.current_has_vcl = false;
        }
        if nal_type == 9 && !self.current_has_vcl && !self.current_nals.is_empty() {
            self.current_nals.push(nal);
            return Ok(());
        }
        if matches!(nal_type, 1..=5) {
            self.current_has_vcl = true;
        }
        self.current_nals.push(nal);
        Ok(())
    }
}

fn find_annex_b_start_code(bytes: &[u8], from: usize) -> Option<(usize, usize)> {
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

fn trim_annex_b_trailing_zeros(mut nal: Vec<u8>) -> Vec<u8> {
    while nal.last() == Some(&0) {
        nal.pop();
    }
    nal
}

fn h264_first_mb_in_slice(nal: &[u8]) -> Option<u32> {
    let mut rbsp = Vec::with_capacity(nal.len());
    let mut zero_count = 0;
    for byte in nal.get(1..)? {
        if zero_count >= 2 && *byte == 3 {
            zero_count = 0;
            continue;
        }
        rbsp.push(*byte);
        zero_count = if *byte == 0 { zero_count + 1 } else { 0 };
    }
    let mut bit_index = 0;
    let mut leading_zero_bits = 0;
    loop {
        let bit = rbsp_bit(&rbsp, bit_index)?;
        bit_index += 1;
        if bit == 1 {
            break;
        }
        leading_zero_bits += 1;
        if leading_zero_bits > 31 {
            return None;
        }
    }
    let mut suffix = 0_u32;
    for _ in 0..leading_zero_bits {
        suffix = (suffix << 1) | u32::from(rbsp_bit(&rbsp, bit_index)?);
        bit_index += 1;
    }
    Some(((1_u32 << leading_zero_bits) - 1) + suffix)
}

fn rbsp_bit(bytes: &[u8], index: usize) -> Option<u8> {
    bytes
        .get(index / 8)
        .map(|byte| (byte >> (7 - index % 8)) & 1)
}

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    use super::{
        AnnexBAccessUnitParser, EncoderInput, FORCE_NVENC_PROBE_ONCE, H264HardwareDecoderDevice,
        H264HardwareEncoderDevice, ffmpeg_decoder_arguments, ffmpeg_encoder_arguments,
        h264_first_mb_in_slice, parse_ffmpeg_decoder_names, parse_ffmpeg_h264_codec_names,
        parse_ffmpeg_hwaccel_names, short_diagnostic,
    };

    pub fn force_nvenc_probe_once_on_current_thread() {
        FORCE_NVENC_PROBE_ONCE.with(|force| force.set(true));
    }
    use superiorteams_media_core::codec::{
        HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
    };

    pub fn h264_hardware_names_from_listing(listing: &str) -> Vec<String> {
        parse_ffmpeg_h264_codec_names(listing)
    }

    pub fn hardware_acceleration_names_from_listing(listing: &str) -> Vec<String> {
        parse_ffmpeg_hwaccel_names(listing)
    }

    pub fn h264_decoder_names_from_listing(listing: &str) -> Vec<String> {
        parse_ffmpeg_decoder_names(listing)
    }

    pub fn short_hardware_diagnostic(output: &str) -> String {
        short_diagnostic(output)
    }

    pub fn first_macroblock_in_slice(data: &[u8]) -> Option<u32> {
        h264_first_mb_in_slice(data)
    }

    pub fn vulkan_video_arguments() -> (Vec<String>, Vec<String>) {
        let config = VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            64,
            48,
            30,
            1,
            250_000,
            10,
            HardwareAccelerationPolicy::PreferHardware,
        )
        .expect("test encoder configuration should be valid");
        let encoder = ffmpeg_encoder_arguments(
            &H264HardwareEncoderDevice::VulkanVideo {
                physical_device_index: 2,
            },
            config,
            EncoderInput::RawPipe,
            false,
        );
        let decoder = ffmpeg_decoder_arguments(
            &H264HardwareDecoderDevice::VulkanVideo {
                physical_device_index: 2,
            },
            64,
            48,
            false,
        );
        (encoder, decoder)
    }

    pub fn qsv_arguments() -> (Vec<String>, Vec<String>) {
        let config = VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            640,
            480,
            30,
            1,
            1_000_000,
            30,
            HardwareAccelerationPolicy::PreferHardware,
        )
        .expect("test encoder configuration should be valid");
        let encoder = ffmpeg_encoder_arguments(
            &H264HardwareEncoderDevice::Qsv {
                render_node: std::path::PathBuf::from("/dev/dri/renderD128"),
            },
            config,
            EncoderInput::RawPipe,
            false,
        );
        let decoder = ffmpeg_decoder_arguments(
            &H264HardwareDecoderDevice::Qsv {
                render_node: std::path::PathBuf::from("/dev/dri/renderD128"),
            },
            640,
            480,
            false,
        );
        (encoder, decoder)
    }

    pub fn annex_b_access_unit_nals(chunks: &[&[u8]]) -> Result<Vec<Vec<Vec<u8>>>, String> {
        let mut parser = AnnexBAccessUnitParser::default();
        let mut access_units = Vec::new();
        for chunk in chunks {
            parser
                .push(chunk, |nals| {
                    access_units.push(nals.iter().map(|nal| nal.to_vec()).collect());
                    Ok(())
                })
                .map_err(|error| error.to_string())?;
        }
        parser
            .finish(|nals| {
                access_units.push(nals.iter().map(|nal| nal.to_vec()).collect());
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        Ok(access_units)
    }
}
