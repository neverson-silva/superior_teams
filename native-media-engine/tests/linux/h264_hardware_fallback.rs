#![cfg(target_os = "linux")]

use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use superiorteams_media_engine::{
    LinuxVideoCodecBackend, LinuxVideoEncoderRequest, NativeMediaEngine,
    core::codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
    core::frame::{
        Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};
use superiorteams_media_platform::ffmpeg_h264_test_support;

const CHILD_MARKER: &str = "SUPERIORTEAMS_H264_FALLBACK_TEST_CHILD";
const TEST_NAME: &str = "hardware_submission_failure_before_output_falls_back_to_openh264";

fn nv12_frame(sequence: u64) -> VideoFrame {
    let width = 64;
    let height = 48;
    let y_len = width * height;
    let mut bytes = vec![96_u8; y_len + y_len / 2];
    bytes[y_len..].fill(128);
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: PixelFormat::Nv12,
                width: width as u32,
                height: height as u32,
                planes: vec![
                    VideoPlaneLayout {
                        offset: Some(0),
                        row_stride: width,
                        rows: height,
                    },
                    VideoPlaneLayout {
                        offset: Some(y_len),
                        row_stride: width,
                        rows: height / 2,
                    },
                ],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .unwrap()
}

fn exercise_fallback() {
    ffmpeg_h264_test_support::force_nvenc_probe_once_on_current_thread();
    let engine = NativeMediaEngine::for_host();
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        64,
        48,
        30,
        1,
        250_000,
        1,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .unwrap();
    let mut encoder = engine
        .video()
        .open_encoder(LinuxVideoEncoderRequest {
            config,
            packet_queue_capacity: 8,
            max_packet_bytes: 1024 * 1024,
        })
        .unwrap();
    assert_eq!(encoder.backend(), LinuxVideoCodecBackend::FfmpegNvenc);

    for sequence in 0..3 {
        engine
            .video()
            .submit_encoder_frame(&mut encoder, &nv12_frame(sequence))
            .unwrap();
        if sequence == 0 {
            // Let the fake FFmpeg process consume one frame and exit before
            // the next write, making the broken pipe deterministic.
            thread::sleep(Duration::from_millis(100));
        }
    }
    engine.video().finish_encoder(&mut encoder).unwrap();

    assert_eq!(encoder.backend(), LinuxVideoCodecBackend::OpenH264Software);
    assert!(
        encoder
            .metrics()
            .hardware_fallback_reason
            .as_deref()
            .is_some_and(|reason| {
                reason.contains("switched to OpenH264")
                    && reason.contains("injected encoder session failure")
            })
    );
    let metrics = encoder.metrics();
    assert_eq!(metrics.frames_submitted, 3);
    assert!(metrics.frames_dropped <= 1);
    assert_eq!(metrics.frames_output + metrics.frames_dropped, 3);
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    assert_eq!(packets.len() as u64, metrics.frames_output);
    assert!(!packets.is_empty());
    assert!(encoder.stream_config().is_some());
}

#[test]
fn hardware_submission_failure_before_output_falls_back_to_openh264() {
    if env::var_os(CHILD_MARKER).is_some() {
        exercise_fallback();
        return;
    }

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!(
        "superiorteams-h264-fallback-{}-{unique}",
        std::process::id()
    ));
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let fake_ffmpeg = bin.join("ffmpeg");
    fs::write(
        &fake_ffmpeg,
        "#!/bin/sh\ncase \"$*\" in *testsrc2=size=*) exit 0 ;; esac\ndd if=/dev/stdin of=/dev/null bs=4608 count=1 2>/dev/null\necho 'h264_nvenc: injected encoder session failure (NV_ENC_ERR_DEVICE_NOT_EXIST)' >&2\nexit 23\n",
    )
    .unwrap();
    let mut permissions = fs::metadata(&fake_ffmpeg).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&fake_ffmpeg, permissions).unwrap();

    let mut search_paths = vec![bin];
    if let Some(existing) = env::var_os("PATH") {
        search_paths.extend(env::split_paths(&existing));
    }
    let path = env::join_paths(search_paths).unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .args(["--exact", TEST_NAME, "--nocapture"])
        .env(CHILD_MARKER, "1")
        .env("PATH", path)
        .status()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(child.success(), "fallback subprocess exited with {child}");
}
