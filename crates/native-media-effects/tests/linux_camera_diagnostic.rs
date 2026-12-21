#![cfg(target_os = "linux")]

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use native_media_effects::{BackgroundMode, BlurIntensity, NativeMediaEffects, VideoControlPort};
use superiorteams_media_engine::{
    NativeMediaEngine, VideoCaptureRequest, VideoCaptureSession, VideoPreviewFrame,
    VideoPreviewPixelFormat, VideoSourceId,
    core::{
        codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
        frame::VideoFrame,
    },
};

/// Live Linux camera + effects + H.264 receiver-path diagnostic.
///
/// Set `SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR` to a private output directory,
/// then run this ignored test. The numbered source frames can be replayed with
/// `blur_replay` to compare the exact same camera inputs across providers.
#[test]
#[ignore = "requires an attached Linux camera and explicit private diagnostics directory"]
fn linux_camera_blur_pipeline_and_h264_receive_path() {
    let output_dir = std::env::var_os("SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR")
        .map(std::path::PathBuf::from)
        .expect("set SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR to a private output directory");
    fs::create_dir_all(&output_dir).expect("create diagnostics directory");

    let engine = NativeMediaEngine::for_host();
    let video = engine.realtime_video_io();
    let cameras = video.discover_cameras().expect("discover V4L2 cameras");
    eprintln!("Linux camera candidates: {cameras:#?}");
    let camera = if let Some(requested_id) = std::env::var_os("SUPERIOR_SEGMENTATION_CAMERA_ID") {
        let requested_id = requested_id.to_string_lossy();
        cameras
            .iter()
            .find(|camera| camera.id.as_str() == requested_id.as_ref() && camera.available)
            .expect("SUPERIOR_SEGMENTATION_CAMERA_ID must name an available camera")
    } else {
        cameras
            .iter()
            .find(|camera| camera.available)
            .expect("a camera must be available")
    };
    let mut capture = video
        .start_capture(VideoCaptureRequest {
            source: VideoSourceId::Camera(camera.id.clone()),
            frames_per_second: 30,
            queue_capacity: 2,
        })
        .expect("start native Linux camera capture");
    let first_frame = next_frame(&mut capture, Duration::from_secs(8));
    let width = first_frame.metadata().format.width;
    let height = first_frame.metadata().format.height;
    assert!(width.is_multiple_of(2) && height.is_multiple_of(2));

    let effects = NativeMediaEffects::new().expect("initialize native effects");
    effects
        .video()
        .set_virtual_background(BackgroundMode::Blur(BlurIntensity::High))
        .expect("enable blur");
    let processor = effects
        .create_video_pipeline()
        .expect("create the shared segmentation pipeline");
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        width,
        height,
        30,
        1,
        2_000_000,
        60,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .expect("valid H.264 encoder configuration");
    let mut encoder = video
        .open_encoder(config, &first_frame, 3, 4 * 1024 * 1024)
        .expect("open Linux H.264 encoder");
    encoder
        .set_video_processor(Some(Box::new(processor)))
        .expect("install the same effects processor used by the meeting sender");

    let mut decoder = None;
    let mut decode_count = 0_u64;
    let mut encode_times_us = Vec::with_capacity(30);
    let mut sequence_gaps = 0_u64;
    let mut previous_sequence = None;
    let mut first_local_processed = None::<(VideoPreviewFrame, u64)>;
    let mut first_remote_decoded = None::<(VideoPreviewFrame, u64)>;

    for index in 0..30_u64 {
        let source = if index == 0 {
            first_frame.clone()
        } else {
            next_frame(&mut capture, Duration::from_secs(2))
        };
        let sequence = source.metadata().sequence;
        if let Some(previous) = previous_sequence
            && sequence > previous + 1
        {
            sequence_gaps += sequence - previous - 1;
        }
        previous_sequence = Some(sequence);

        let source_preview = video
            .copy_for_preview(&source)
            .expect("convert the captured frame using the engine preview adapter");
        save_preview(&output_dir, &format!("{index}.png"), &source_preview);

        let started = Instant::now();
        encoder
            .encode(&source)
            .expect("process and encode camera frame");
        encode_times_us.push(started.elapsed().as_micros() as u64);
        let processed = encoder
            .latest_processed_frame()
            .expect("Linux encoder should expose the exact processed frame it submits");
        assert_eq!(processed.metadata().sequence, sequence);
        let local_preview = video
            .copy_for_preview(&processed)
            .expect("convert the processed encoder frame for local preview");
        if index == 0 {
            first_local_processed = Some((local_preview.clone(), sequence));
        }
        if matches!(index, 0 | 14 | 29) {
            save_preview(
                &output_dir,
                &format!("{index}-encoder-preview.png"),
                &local_preview,
            );
        }

        while let Some(packet) = encoder.try_next_packet() {
            if decoder.is_none() {
                let stream = encoder
                    .stream_config()
                    .expect("encoded stream config should be available");
                decoder = Some(
                    video
                        .open_decoder(stream, HardwareAccelerationPolicy::PreferHardware, 3)
                        .expect("open local H.264 receive decoder"),
                );
            }
            decoder
                .as_mut()
                .expect("decoder created above")
                .decode(&packet)
                .expect("decode the packet as a receiving participant would");
            collect_decoded(
                &engine,
                decoder.as_ref().expect("decoder created above").as_ref(),
                &output_dir,
                &mut decode_count,
                &mut first_remote_decoded,
            );
        }
    }
    encoder.finish().expect("finish H.264 encoder");
    while let Some(packet) = encoder.try_next_packet() {
        if decoder.is_none() {
            let stream = encoder.stream_config().expect("encoded stream config");
            decoder = Some(
                video
                    .open_decoder(stream, HardwareAccelerationPolicy::PreferHardware, 3)
                    .expect("open local H.264 decoder"),
            );
        }
        decoder
            .as_mut()
            .expect("decoder created above")
            .decode(&packet)
            .expect("decode the final H.264 packet");
        collect_decoded(
            &engine,
            decoder.as_ref().expect("decoder created above").as_ref(),
            &output_dir,
            &mut decode_count,
            &mut first_remote_decoded,
        );
    }
    if let Some(decoder) = decoder.as_mut() {
        decoder.finish().expect("finish H.264 decoder");
        collect_decoded(
            &engine,
            decoder.as_ref(),
            &output_dir,
            &mut decode_count,
            &mut first_remote_decoded,
        );
    }
    encode_times_us.sort_unstable();
    let median_us = encode_times_us[encode_times_us.len() / 2];
    let p95_us = encode_times_us[encode_times_us.len() * 95 / 100];
    eprintln!(
        "camera={} size={}x{} frames=30 sequence_gaps={} encoder_median_us={} encoder_p95_us={} decoded_h264_frames={} output={}",
        camera.name,
        width,
        height,
        sequence_gaps,
        median_us,
        p95_us,
        decode_count,
        output_dir.display(),
    );
    assert_eq!(
        decode_count, 30,
        "every submitted camera frame should decode"
    );
    if let (Some((local, _sequence)), Some((remote, _remote_sequence))) =
        (first_local_processed, first_remote_decoded)
    {
        assert_eq!(remote.width, local.width);
        assert_eq!(remote.height, local.height);
        if remote.format == local.format && remote.pixels.len() == local.pixels.len() {
            let channels = match remote.format {
                VideoPreviewPixelFormat::Bgra8 => 3,
                VideoPreviewPixelFormat::I420 => 1,
            };
            let mae = if channels == 3 {
                remote
                    .pixels
                    .chunks_exact(4)
                    .zip(local.pixels.chunks_exact(4))
                    .flat_map(|(a, b)| a[..3].iter().zip(&b[..3]))
                    .map(|(a, b)| a.abs_diff(*b) as u64)
                    .sum::<u64>() as f64
                    / (width * height * 3) as f64
            } else {
                f64::NAN
            };
            eprintln!("first decoded H.264 vs encoder preview RGB MAE={mae:.3}/255");
            if mae.is_finite() {
                assert!(mae < 15.0);
            }
        }
        save_preview(&output_dir, "0-h264-decoded.png", &remote);
    }
    // Release frame and codec owners before asking V4L2 to restore its prior
    // camera mode. The initial capture frame is intentionally cloned into the
    // encoder setup and otherwise keeps the device lease alive here.
    drop(decoder);
    drop(encoder);
    drop(first_frame);
    capture.stop().expect("stop camera capture");
}

fn next_frame(capture: &mut Box<dyn VideoCaptureSession>, timeout: Duration) -> VideoFrame {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = capture.try_next_frame().expect("read native camera queue") {
            return frame;
        }
        assert!(Instant::now() < deadline, "camera did not deliver a frame");
        thread::sleep(Duration::from_millis(2));
    }
}

fn collect_decoded(
    engine: &NativeMediaEngine,
    decoder: &dyn superiorteams_media_engine::RealtimeVideoDecoder,
    output_dir: &Path,
    count: &mut u64,
    first_frame: &mut Option<(VideoPreviewFrame, u64)>,
) {
    while let Some(frame) = decoder.try_next_frame() {
        let preview = engine
            .realtime_video_io()
            .copy_for_preview(&frame)
            .expect("preview decoded frame");
        if *count == 0 {
            first_frame.replace((preview.clone(), frame.metadata().sequence));
            save_preview(output_dir, "0-h264-decoded.png", &preview);
        }
        *count += 1;
    }
}

fn save_preview(output_dir: &Path, filename: &str, preview: &VideoPreviewFrame) {
    let (width, height) = (preview.width as usize, preview.height as usize);
    match preview.format {
        VideoPreviewPixelFormat::Bgra8 => {
            let mut rgba = preview.pixels.clone();
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            image::save_buffer(
                output_dir.join(filename),
                &rgba,
                preview.width,
                preview.height,
                image::ColorType::Rgba8,
            )
            .expect("save camera preview image");
        }
        VideoPreviewPixelFormat::I420 => {
            let y_len = width * height;
            let chroma_width = width.div_ceil(2);
            let chroma_height = height.div_ceil(2);
            let chroma_len = chroma_width * chroma_height;
            let (y, chroma) = preview.pixels.split_at(y_len);
            let (u, v) = chroma.split_at(chroma_len);
            let mut rgba = vec![0_u8; width * height * 4];
            for row in 0..height {
                for col in 0..width {
                    let y_value = f32::from(y[row * width + col]) - 16.0;
                    let chroma_index = (row / 2) * chroma_width + col / 2;
                    let u_value = f32::from(u[chroma_index]) - 128.0;
                    let v_value = f32::from(v[chroma_index]) - 128.0;
                    let offset = (row * width + col) * 4;
                    rgba[offset] = (1.164 * y_value + 1.596 * v_value).clamp(0.0, 255.0) as u8;
                    rgba[offset + 1] = (1.164 * y_value - 0.392 * u_value - 0.813 * v_value)
                        .clamp(0.0, 255.0) as u8;
                    rgba[offset + 2] = (1.164 * y_value + 2.017 * u_value).clamp(0.0, 255.0) as u8;
                    rgba[offset + 3] = 255;
                }
            }
            image::save_buffer(
                output_dir.join(filename),
                &rgba,
                preview.width,
                preview.height,
                image::ColorType::Rgba8,
            )
            .expect("save converted camera preview image");
        }
    }
}
