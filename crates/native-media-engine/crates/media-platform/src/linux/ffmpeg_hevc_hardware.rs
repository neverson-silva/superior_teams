//! Linux HEVC Main hardware probes and FFmpeg device argument builders.
//!
//! Every candidate is accepted only after FFmpeg processes a bounded synthetic
//! frame through that exact encoder or decoder. Listing a wrapper is not
//! treated as proof that the host device supports it.

use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
    time::{SystemTime, UNIX_EPOCH},
};

use super::super::{
    CODEC_PROBE_TIMEOUT, command_output_text, drm_render_nodes, run_bounded_command,
    vulkan_hardware_device_indices,
};
use super::VideoEncoderConfig;
use super::ffmpeg_hevc::{
    hevc_main_8bit_sps_dimensions, nv12_frame_len, validate_hevc_main_probe_bitstream,
};
use superiorteams_media_core::codec::{EncodedVideoStreamConfig, VideoCodecProfile};

const PROBE_WIDTH: u32 = 64;
const PROBE_HEIGHT: u32 = 48;
const MAX_PROBE_DIAGNOSTIC_BYTES: usize = 2 * 1024;
const MAX_PROBE_BITSTREAM_BYTES: usize = 2 * 32 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum HevcHardwareEncoderDevice {
    Nvenc { cuda_ordinal: u32 },
    Qsv { render_node: PathBuf },
    Vaapi { render_node: PathBuf },
    VulkanVideo { physical_device_index: usize },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum HevcHardwareDecoderDevice {
    Nvdec { cuda_ordinal: u32, cuvid: bool },
    Qsv { render_node: PathBuf },
    Vaapi { render_node: PathBuf },
    VulkanVideo { physical_device_index: usize },
}

impl HevcHardwareEncoderDevice {
    pub(super) fn backend_name(&self) -> String {
        match self {
            Self::Nvenc { cuda_ordinal } => format!("nvenc:cuda:{cuda_ordinal}"),
            Self::Qsv { render_node } => format!("qsv:{}", render_node.display()),
            Self::Vaapi { render_node } => format!("vaapi:{}", render_node.display()),
            Self::VulkanVideo {
                physical_device_index,
            } => format!("vulkan-video:device:{physical_device_index}"),
        }
    }
}

impl HevcHardwareDecoderDevice {
    pub(super) fn backend_name(&self) -> String {
        match self {
            Self::Nvdec {
                cuda_ordinal,
                cuvid,
            } => format!(
                "nvdec:cuda:{cuda_ordinal}{}",
                if *cuvid { ":cuvid" } else { "" }
            ),
            Self::Qsv { render_node } => format!("qsv:{}", render_node.display()),
            Self::Vaapi { render_node } => format!("vaapi:{}", render_node.display()),
            Self::VulkanVideo {
                physical_device_index,
            } => format!("vulkan-video:device:{physical_device_index}"),
        }
    }
}

pub(super) fn probe_hevc_hardware_encoder(
    config: VideoEncoderConfig,
) -> Result<HevcHardwareEncoderDevice, String> {
    if config.profile != VideoCodecProfile::HevcMain {
        return Err("Linux HEVC hardware probe supports Main 8-bit only".into());
    }
    nv12_frame_len(config.width, config.height)?;
    let encoder_names = ffmpeg_names("-encoders")?;
    let mut failures = Vec::new();
    let nvidia_devices = nvidia_gpu_count();

    if encoder_names.iter().any(|name| name == "hevc_nvenc") {
        for cuda_ordinal in 0..nvidia_devices {
            let device = HevcHardwareEncoderDevice::Nvenc { cuda_ordinal };
            match probe_encoder_candidate(&device, config) {
                Ok(()) => return Ok(device),
                Err(reason) => failures.push(format!("{}: {reason}", device.backend_name())),
            }
        }
        if nvidia_devices == 0 {
            failures.push("hevc_nvenc is compiled in, but no NVIDIA device is present".into());
        }
    } else {
        failures.push("FFmpeg does not include hevc_nvenc".into());
    }

    if encoder_names.iter().any(|name| name == "hevc_qsv") {
        for render_node in drm_render_nodes() {
            let device = HevcHardwareEncoderDevice::Qsv { render_node };
            match probe_encoder_candidate(&device, config) {
                Ok(()) => return Ok(device),
                Err(reason) => failures.push(format!("{}: {reason}", device.backend_name())),
            }
        }
    } else {
        failures.push("FFmpeg does not include hevc_qsv".into());
    }

    if encoder_names.iter().any(|name| name == "hevc_vaapi") {
        for render_node in drm_render_nodes() {
            match vaapi_hevc_profiles(&render_node) {
                Ok((encode, _)) if encode => {
                    let device = HevcHardwareEncoderDevice::Vaapi { render_node };
                    match probe_encoder_candidate(&device, config) {
                        Ok(()) => return Ok(device),
                        Err(reason) => {
                            failures.push(format!("{}: {reason}", device.backend_name()))
                        }
                    }
                }
                Ok(_) => failures.push(format!(
                    "VA-API {} does not advertise HEVC Main encode",
                    render_node.display()
                )),
                Err(reason) => failures.push(format!(
                    "VA-API {} probe failed: {reason}",
                    render_node.display()
                )),
            }
        }
    } else {
        failures.push("FFmpeg does not include hevc_vaapi".into());
    }

    if encoder_names.iter().any(|name| name == "hevc_vulkan") {
        match vulkan_hardware_device_indices() {
            Ok(device_indices) => {
                for physical_device_index in device_indices {
                    let device = HevcHardwareEncoderDevice::VulkanVideo {
                        physical_device_index,
                    };
                    match probe_encoder_candidate(&device, config) {
                        Ok(()) => return Ok(device),
                        Err(reason) => {
                            failures.push(format!("{}: {reason}", device.backend_name()))
                        }
                    }
                }
            }
            Err(reason) => failures.push(format!("Vulkan Video enumeration failed: {reason}")),
        }
    } else {
        failures.push("FFmpeg does not include hevc_vulkan".into());
    }

    Err(format!(
        "no usable Linux HEVC Main hardware encoder was found: {}",
        failures.join("; ")
    ))
}

pub(super) fn probe_hevc_hardware_decoder(
    stream_config: &EncodedVideoStreamConfig,
) -> Result<HevcHardwareDecoderDevice, String> {
    let dimensions = stream_config
        .parameter_sets()
        .filter(|nal| nal.len() >= 2 && ((nal[0] >> 1) & 0x3f) == 33)
        .find_map(hevc_main_8bit_sps_dimensions)
        .ok_or_else(|| "HEVC hardware decode probe requires a valid Main 8-bit SPS".to_owned())?;
    if dimensions != (stream_config.width(), stream_config.height()) {
        return Err("HEVC hardware decode probe dimensions do not match the SPS".into());
    }

    probe_hevc_hardware_decoder_dimensions(dimensions.0, dimensions.1)
}

pub(super) fn probe_hevc_main_hardware_decoder() -> Result<HevcHardwareDecoderDevice, String> {
    probe_hevc_hardware_decoder_dimensions(PROBE_WIDTH, PROBE_HEIGHT)
}

fn probe_hevc_hardware_decoder_dimensions(
    width: u32,
    height: u32,
) -> Result<HevcHardwareDecoderDevice, String> {
    nv12_frame_len(width, height)?;
    let decoder_names = ffmpeg_names("-decoders")?;
    let hwaccel_names = ffmpeg_hwaccels().unwrap_or_default();
    let probe_file = create_probe_bitstream(width, height)?;
    let mut failures = Vec::new();
    let nvidia_devices = nvidia_gpu_count();

    if decoder_names.iter().any(|name| name == "hevc_cuvid") {
        for cuda_ordinal in 0..nvidia_devices {
            let device = HevcHardwareDecoderDevice::Nvdec {
                cuda_ordinal,
                cuvid: true,
            };
            match probe_decoder_candidate(&device, &probe_file, width, height) {
                Ok(()) => {
                    let _ = fs::remove_file(&probe_file);
                    return Ok(device);
                }
                Err(reason) => failures.push(format!("{}: {reason}", device.backend_name())),
            }
        }
        if nvidia_devices == 0 {
            failures.push("hevc_cuvid is compiled in, but no NVIDIA device is present".into());
        }
    } else {
        failures.push("FFmpeg does not include hevc_cuvid".into());
    }

    if decoder_names.iter().any(|name| name == "hevc_qsv") {
        for render_node in drm_render_nodes() {
            let device = HevcHardwareDecoderDevice::Qsv { render_node };
            match probe_decoder_candidate(&device, &probe_file, width, height) {
                Ok(()) => {
                    let _ = fs::remove_file(&probe_file);
                    return Ok(device);
                }
                Err(reason) => failures.push(format!("{}: {reason}", device.backend_name())),
            }
        }
    } else {
        failures.push("FFmpeg does not include hevc_qsv decoder".into());
    }

    if decoder_names.iter().any(|name| name == "hevc") {
        for render_node in drm_render_nodes() {
            match vaapi_hevc_profiles(&render_node) {
                Ok((_, decode)) if decode => {
                    let device = HevcHardwareDecoderDevice::Vaapi { render_node };
                    match probe_decoder_candidate(&device, &probe_file, width, height) {
                        Ok(()) => {
                            let _ = fs::remove_file(&probe_file);
                            return Ok(device);
                        }
                        Err(reason) => {
                            failures.push(format!("{}: {reason}", device.backend_name()))
                        }
                    }
                }
                Ok(_) => failures.push(format!(
                    "VA-API {} does not advertise HEVC Main decode",
                    render_node.display()
                )),
                Err(reason) => failures.push(format!(
                    "VA-API {} probe failed: {reason}",
                    render_node.display()
                )),
            }
        }
    }

    if decoder_names.iter().any(|name| name == "hevc")
        && hwaccel_names.iter().any(|name| name == "vulkan")
    {
        match vulkan_hardware_device_indices() {
            Ok(device_indices) => {
                for physical_device_index in device_indices {
                    let device = HevcHardwareDecoderDevice::VulkanVideo {
                        physical_device_index,
                    };
                    match probe_decoder_candidate(&device, &probe_file, width, height) {
                        Ok(()) => {
                            let _ = fs::remove_file(&probe_file);
                            return Ok(device);
                        }
                        Err(reason) => {
                            failures.push(format!("{}: {reason}", device.backend_name()))
                        }
                    }
                }
            }
            Err(reason) => failures.push(format!("Vulkan Video enumeration failed: {reason}")),
        }
    }

    let _ = fs::remove_file(&probe_file);
    Err(format!(
        "no usable Linux HEVC Main hardware decoder was found: {}",
        failures.join("; ")
    ))
}

fn nvidia_gpu_count() -> u32 {
    fs::read_dir("/proc/driver/nvidia/gpus")
        .ok()
        .map(|entries| entries.filter_map(Result::ok).count() as u32)
        .unwrap_or(0)
}

fn ffmpeg_names(argument: &str) -> Result<Vec<String>, String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", argument])?;
    if !output.status.success() {
        return Err(format!(
            "FFmpeg {argument} enumeration failed: {}",
            short_diagnostic(&command_output_text(&output))
        ));
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(text
        .lines()
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            fields
                .iter()
                .position(|field| {
                    field.len() >= 6 && field.chars().all(|c| c.is_ascii_alphabetic() || c == '.')
                })
                .and_then(|index| fields.get(index + 1))
                .map(|name| (*name).to_owned())
        })
        .collect())
}

fn ffmpeg_hwaccels() -> Result<Vec<String>, String> {
    let output = run_bounded_command("ffmpeg", &["-hide_banner", "-hwaccels"])?;
    if !output.status.success() {
        return Err(format!(
            "FFmpeg hardware-acceleration enumeration failed: {}",
            short_diagnostic(&command_output_text(&output))
        ));
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(text
        .lines()
        .skip_while(|line| !line.contains("Hardware acceleration methods:"))
        .skip(1)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect())
}

fn vaapi_hevc_profiles(render_node: &std::path::Path) -> Result<(bool, bool), String> {
    let Some(path) = render_node.to_str() else {
        return Err("DRM render-node path is not valid UTF-8".into());
    };
    let output = run_bounded_command("vainfo", &["--display", "drm", "--device", path])?;
    if !output.status.success() {
        return Err(short_diagnostic(&command_output_text(&output)));
    }
    let text = command_output_text(&output);
    let mut encode = false;
    let mut decode = false;
    for line in text.lines() {
        if line.split(':').next().unwrap_or_default().trim() != "VAProfileHEVCMain" {
            continue;
        }
        encode |= line.contains("VAEntrypointEncSlice");
        decode |= line.contains("VAEntrypointVLD");
    }
    Ok((encode, decode))
}

fn probe_encoder_candidate(
    device: &HevcHardwareEncoderDevice,
    config: VideoEncoderConfig,
) -> Result<(), String> {
    let arguments = hevc_encoder_arguments(device, config, true);
    let output = run_bounded_hevc_encoder_probe(&arguments)
        .map_err(|error| format!("synthetic Main 8-bit encode probe failed: {error}"))?;
    check_candidate_output(&output, "HEVC hardware encoder")?;
    validate_hevc_main_probe_bitstream(&output.stdout, config.width, config.height, 2).map(|_| ())
}

fn run_bounded_hevc_encoder_probe(arguments: &[String]) -> Result<Output, String> {
    let mut child = Command::new("ffmpeg")
        .args(arguments.iter().map(String::as_str))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start FFmpeg HEVC encoder probe: {error}"))?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("FFmpeg HEVC encoder probe stdout was not created".into());
    };
    let Some(stderr) = child.stderr.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("FFmpeg HEVC encoder probe stderr was not created".into());
    };

    let output_exceeded = Arc::new(AtomicBool::new(false));
    let stdout_exceeded = Arc::clone(&output_exceeded);
    let stdout_reader = thread::Builder::new()
        .name("superiorteams-hevc-probe-stdout".into())
        .spawn(move || read_probe_stdout(stdout, stdout_exceeded))
        .map_err(|error| {
            let _ = child.kill();
            let _ = child.wait();
            format!("could not start HEVC probe output reader: {error}")
        })?;
    let stderr_reader = match thread::Builder::new()
        .name("superiorteams-hevc-probe-stderr".into())
        .spawn(move || read_probe_stderr(stderr))
    {
        Ok(reader) => reader,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_reader.join();
            return Err(format!(
                "could not start HEVC probe diagnostic reader: {error}"
            ));
        }
    };

    let deadline = std::time::Instant::now() + CODEC_PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if output_exceeded.load(Ordering::Relaxed) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!(
                    "HEVC encoder probe output exceeded {} bytes",
                    MAX_PROBE_BITSTREAM_BYTES
                ));
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!(
                    "FFmpeg probe exceeded its {} second timeout",
                    CODEC_PROBE_TIMEOUT.as_secs()
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("could not poll FFmpeg HEVC probe: {error}"));
            }
        }
    };
    let stdout = stdout_reader
        .join()
        .map_err(|_| "FFmpeg HEVC probe output reader panicked".to_owned())?
        .map_err(|error| format!("could not read FFmpeg HEVC probe output: {error}"))?;
    let stderr = stderr_reader
        .join()
        .map_err(|_| "FFmpeg HEVC probe diagnostic reader panicked".to_owned())?
        .map_err(|error| format!("could not read FFmpeg HEVC probe diagnostics: {error}"))?;
    if output_exceeded.load(Ordering::Relaxed) {
        return Err(format!(
            "HEVC encoder probe output exceeded {} bytes",
            MAX_PROBE_BITSTREAM_BYTES
        ));
    }
    let status = status?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn read_probe_stdout(mut stdout: impl Read, exceeded: Arc<AtomicBool>) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::with_capacity(MAX_PROBE_BITSTREAM_BYTES.min(64 * 1024));
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        let count = stdout.read(&mut chunk)?;
        if count == 0 {
            return Ok(output);
        }
        let remaining = MAX_PROBE_BITSTREAM_BYTES.saturating_sub(output.len());
        output.extend_from_slice(&chunk[..count.min(remaining)]);
        if count > remaining {
            exceeded.store(true, Ordering::Relaxed);
        }
    }
}

fn read_probe_stderr(mut stderr: impl Read) -> std::io::Result<Vec<u8>> {
    let mut retained = std::collections::VecDeque::with_capacity(MAX_PROBE_DIAGNOSTIC_BYTES);
    let mut chunk = [0_u8; 1024];
    loop {
        let count = stderr.read(&mut chunk)?;
        if count == 0 {
            return Ok(retained.into_iter().collect());
        }
        for byte in &chunk[..count] {
            if retained.len() == MAX_PROBE_DIAGNOSTIC_BYTES {
                retained.pop_front();
            }
            retained.push_back(*byte);
        }
    }
}

fn probe_decoder_candidate(
    device: &HevcHardwareDecoderDevice,
    bitstream: &std::path::Path,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let arguments = hevc_decoder_arguments(device, bitstream, true);
    let references = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    let output = run_bounded_command("ffmpeg", &references).map_err(|error| {
        format!(
            "synthetic Main 8-bit decode exceeded the {}s probe budget: {error}",
            CODEC_PROBE_TIMEOUT.as_secs()
        )
    })?;
    check_candidate_output(&output, "HEVC hardware decoder")?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|luma| luma.checked_add(luma / 2))
        .ok_or_else(|| "HEVC hardware probe frame size overflow".to_owned())?;
    if output.stdout.len() != expected {
        return Err(format!(
            "device returned {} NV12 bytes for one {width}x{height} frame; expected {expected}",
            output.stdout.len()
        ));
    }
    Ok(())
}

fn check_candidate_output(output: &Output, label: &str) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(short_diagnostic(&format!(
            "{label} returned {}: {}",
            output.status,
            command_output_text(output)
        )))
    }
}

fn create_probe_bitstream(width: u32, height: u32) -> Result<PathBuf, String> {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock unavailable for HEVC probe: {error}"))?
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "superiorteams-hevc-hardware-probe-{}-{unique}.hevc",
        std::process::id()
    ));
    let Some(path_text) = path.to_str() else {
        return Err("temporary HEVC probe path is not valid UTF-8".into());
    };
    let size = format!("{width}x{height}");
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
            &format!("color=c=black:s={size}:r=1"),
            "-frames:v",
            "1",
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
            "main",
            "-pix_fmt",
            "yuv420p",
            "-threads",
            "1",
            "-x265-params",
            "repeat-headers=1:annexb=1:aud=1:bframes=0:pools=1:frame-threads=1:log-level=error",
            "-f",
            "hevc",
            "-y",
            path_text,
        ],
    )?;
    if !output.status.success() {
        let _ = fs::remove_file(&path);
        return Err(format!(
            "could not create bounded HEVC Main decoder probe bitstream: {}",
            short_diagnostic(&command_output_text(&output))
        ));
    }
    Ok(path)
}

pub(super) fn hevc_encoder_arguments(
    device: &HevcHardwareEncoderDevice,
    config: VideoEncoderConfig,
    probe: bool,
) -> Vec<String> {
    let mut args = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
    ];
    match device {
        HevcHardwareEncoderDevice::Nvenc { cuda_ordinal } => args.extend([
            "-init_hw_device".into(),
            format!("cuda=superiorteams_hevc_cuda:{cuda_ordinal}"),
            "-filter_hw_device".into(),
            "superiorteams_hevc_cuda".into(),
        ]),
        HevcHardwareEncoderDevice::Qsv { render_node } => args.extend([
            "-init_hw_device".into(),
            format!(
                "qsv=superiorteams_hevc_qsv,child_device={}",
                render_node.display()
            ),
            "-filter_hw_device".into(),
            "superiorteams_hevc_qsv".into(),
        ]),
        HevcHardwareEncoderDevice::Vaapi { render_node } => args.extend([
            "-init_hw_device".into(),
            format!("vaapi=superiorteams_hevc_vaapi:{}", render_node.display()),
            "-filter_hw_device".into(),
            "superiorteams_hevc_vaapi".into(),
        ]),
        HevcHardwareEncoderDevice::VulkanVideo {
            physical_device_index,
        } => args.extend([
            "-init_hw_device".into(),
            format!("vulkan=superiorteams_hevc_vk:{physical_device_index}"),
            "-filter_hw_device".into(),
            "superiorteams_hevc_vk".into(),
        ]),
    }
    if probe {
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
    } else {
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
    args.extend(["-vf".into(), encoder_upload_filter(device, probe).into()]);
    args.extend([
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-c:v".into(),
        encoder_name(device).into(),
        "-profile:v".into(),
        "main".into(),
        "-b:v".into(),
        config.target_bitrate_bps.to_string(),
        "-g".into(),
        config.keyframe_interval.to_string(),
        "-bf".into(),
        "0".into(),
        "-bsf:v".into(),
        "dump_extra=freq=keyframe".into(),
        "-flush_packets".into(),
        "1".into(),
    ]);
    match device {
        HevcHardwareEncoderDevice::Nvenc { .. } => args.extend([
            "-preset".into(),
            "p4".into(),
            "-tune".into(),
            "ll".into(),
            "-zerolatency".into(),
            "1".into(),
            "-delay".into(),
            "0".into(),
        ]),
        HevcHardwareEncoderDevice::Qsv { .. } => args.extend([
            "-preset".into(),
            "veryfast".into(),
            "-async_depth".into(),
            "1".into(),
            "-look_ahead".into(),
            "0".into(),
        ]),
        HevcHardwareEncoderDevice::Vaapi { .. } | HevcHardwareEncoderDevice::VulkanVideo { .. } => {
            args.extend(["-async_depth".into(), "1".into()])
        }
    }
    args.extend(["-f".into(), "hevc".into(), "pipe:1".into()]);
    args
}

fn encoder_name(device: &HevcHardwareEncoderDevice) -> &'static str {
    match device {
        HevcHardwareEncoderDevice::Nvenc { .. } => "hevc_nvenc",
        HevcHardwareEncoderDevice::Qsv { .. } => "hevc_qsv",
        HevcHardwareEncoderDevice::Vaapi { .. } => "hevc_vaapi",
        HevcHardwareEncoderDevice::VulkanVideo { .. } => "hevc_vulkan",
    }
}

fn encoder_upload_filter(device: &HevcHardwareEncoderDevice, probe: bool) -> &'static str {
    match (device, probe) {
        (HevcHardwareEncoderDevice::Qsv { .. }, _) => "format=nv12,hwupload=extra_hw_frames=64",
        (HevcHardwareEncoderDevice::Nvenc { .. }, _)
        | (HevcHardwareEncoderDevice::Vaapi { .. }, _)
        | (HevcHardwareEncoderDevice::VulkanVideo { .. }, _) => "format=nv12,hwupload",
    }
}

pub(super) fn hevc_decoder_arguments(
    device: &HevcHardwareDecoderDevice,
    input: &std::path::Path,
    probe: bool,
) -> Vec<String> {
    let mut args = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-threads".into(),
        "1".into(),
    ];
    match device {
        HevcHardwareDecoderDevice::Nvdec {
            cuda_ordinal,
            cuvid: false,
        } => args.extend([
            "-init_hw_device".into(),
            format!("cuda=superiorteams_hevc_cuda:{cuda_ordinal}"),
            "-hwaccel".into(),
            "cuda".into(),
            "-hwaccel_device".into(),
            "superiorteams_hevc_cuda".into(),
            "-hwaccel_output_format".into(),
            "cuda".into(),
        ]),
        HevcHardwareDecoderDevice::Nvdec {
            cuda_ordinal,
            cuvid: true,
        } => args.extend([
            "-c:v".into(),
            "hevc_cuvid".into(),
            "-gpu".into(),
            cuda_ordinal.to_string(),
        ]),
        HevcHardwareDecoderDevice::Qsv { render_node } => args.extend([
            "-init_hw_device".into(),
            format!(
                "qsv=superiorteams_hevc_qsv,child_device={}",
                render_node.display()
            ),
            "-hwaccel".into(),
            "qsv".into(),
            "-hwaccel_device".into(),
            "superiorteams_hevc_qsv".into(),
            "-hwaccel_output_format".into(),
            "qsv".into(),
        ]),
        HevcHardwareDecoderDevice::Vaapi { render_node } => args.extend([
            "-init_hw_device".into(),
            format!("vaapi=superiorteams_hevc_vaapi:{}", render_node.display()),
            "-hwaccel".into(),
            "vaapi".into(),
            "-hwaccel_device".into(),
            "superiorteams_hevc_vaapi".into(),
            "-hwaccel_output_format".into(),
            "vaapi".into(),
        ]),
        HevcHardwareDecoderDevice::VulkanVideo {
            physical_device_index,
        } => args.extend([
            "-init_hw_device".into(),
            format!("vulkan=superiorteams_hevc_vk:{physical_device_index}"),
            "-hwaccel".into(),
            "vulkan".into(),
            "-hwaccel_device".into(),
            "superiorteams_hevc_vk".into(),
            "-hwaccel_output_format".into(),
            "vulkan".into(),
        ]),
    }
    args.extend([
        "-f".into(),
        "hevc".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-vf".into(),
        "hwdownload,format=nv12".into(),
        "-pix_fmt".into(),
        "nv12".into(),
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

fn short_diagnostic(text: &str) -> String {
    let mut output = text
        .trim()
        .chars()
        .take(MAX_PROBE_DIAGNOSTIC_BYTES)
        .collect::<String>();
    if text.trim().chars().count() > MAX_PROBE_DIAGNOSTIC_BYTES {
        output.push('…');
    }
    output
}
