//! Encoding for local video.
use super::*;

pub(in crate::application::meeting_call) fn scaled_video_dimensions(
    width: u32,
    height: u32,
    max_fs: Option<u32>,
) -> (u32, u32) {
    let Some(max_fs) = max_fs.filter(|fs| *fs > 0) else {
        return (width, height);
    };
    let macroblocks = |w: f64, h: f64| -> u32 { ((w / 16.0).ceil() * (h / 16.0).ceil()) as u32 };
    let (wf, hf) = (f64::from(width), f64::from(height));
    if macroblocks(wf, hf) <= max_fs {
        return (width, height);
    }
    let mut scale = (f64::from(macroblocks(wf, hf)) / f64::from(max_fs)).sqrt();
    while macroblocks(wf / scale, hf / scale) > max_fs && scale < 16.0 {
        scale *= 1.01;
    }
    let even = |value: f64| -> u32 {
        let rounded = (value.round() as u32).max(16);
        (rounded & !1).max(16)
    };
    let mut dst_w = even(wf / scale);
    let mut dst_h = even(hf / scale);
    while macroblocks(f64::from(dst_w), f64::from(dst_h)) > max_fs && dst_w > 16 && dst_h > 16 {
        dst_w = (dst_w - 2).max(16);
        dst_h = (dst_h - 2).max(16);
    }
    (dst_w, dst_h)
}

pub(in crate::application::meeting_call) fn local_video_target_bitrate_bps(
    width: u32,
    height: u32,
    max_bitrate_bps: Option<u64>,
) -> u32 {
    let default_bitrate = if width >= 1920 || height >= 1080 {
        3_000_000
    } else {
        2_000_000
    };
    max_bitrate_bps
        .filter(|bitrate| *bitrate > 0)
        .and_then(|bitrate| u32::try_from(bitrate).ok())
        .map(|bitrate| bitrate.clamp(150_000, default_bitrate))
        .unwrap_or(default_bitrate)
}

pub(in crate::application::meeting_call) fn open_local_video_encoder(
    kind: LocalVideoKind,
    generation: u64,
    first_frame: &superiorteams_media_engine::core::frame::VideoFrame,
    video_effects_enabled: bool,
    max_bitrate_bps: Option<u64>,
    max_fs: Option<u32>,
) -> Result<Box<dyn RealtimeVideoEncoder>, String> {
    let video = NativeMediaEngine::for_host().realtime_video_io();
    let format = &first_frame.metadata().format;
    let (width, height) = scaled_video_dimensions(format.width, format.height, max_fs);
    let target_bitrate = local_video_target_bitrate_bps(width, height, max_bitrate_bps);
    let mut config = match VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        width,
        height,
        30,
        1,
        target_bitrate,
        60,
        HardwareAccelerationPolicy::PreferHardware,
    ) {
        Ok(config) => config,
        Err(error) => return Err(error.to_string()),
    };
    #[cfg(target_os = "macos")]
    if kind == LocalVideoKind::Camera && video_effects_enabled {
        // The active meeting effects processor produces BGRA frames. Keep the
        // normal no-effects path in the camera's native format, then renegotiate
        // the encoder when the user turns an effect on or off.
        config.input_pixel_format =
            Some(superiorteams_media_engine::core::frame::PixelFormat::Bgra8);
    }
    crate::startup_trace::meeting_event(
        "meeting_media_stage",
        generation,
        "meeting-call",
        &format!(
            "kind={} stage=encoder_config width={} height={} source_pixel_format={:?} encoder_input_pixel_format={:?}",
            if kind == LocalVideoKind::Camera {
                "camera"
            } else {
                "screen"
            },
            width,
            height,
            format.pixel_format,
            config.input_pixel_format,
        ),
    );
    let encoder = match video.open_encoder(config, first_frame, 3, 4 * 1024 * 1024) {
        Ok(encoder) => encoder,
        Err(error) => return Err(error.to_string()),
    };
    Ok(encoder)
}

pub(in crate::application::meeting_call) fn open_local_video_pipeline(
    kind: LocalVideoKind,
    generation: u64,
    source: VideoSourceId,
    video_effects_enabled: bool,
    is_current: &impl Fn() -> bool,
) -> Result<
    (
        Box<dyn VideoCaptureSession>,
        superiorteams_media_engine::core::frame::VideoFrame,
        StdInstant,
        Box<dyn RealtimeVideoEncoder>,
    ),
    String,
> {
    let video = NativeMediaEngine::for_host().realtime_video_io();
    let mut capture: Box<dyn VideoCaptureSession> = match (kind, &source) {
        // Camera frames come from the shared capture host: when the pre-join
        // preview (or a join lease) already runs the camera, the meeting
        // attaches to that session instead of opening a second one.
        (LocalVideoKind::Camera, VideoSourceId::DefaultCamera) => Box::new(
            crate::infrastructure::local::camera_capture_hub::acquire_if_current(None, is_current)?,
        ),
        (LocalVideoKind::Camera, VideoSourceId::Camera(id)) => Box::new(
            crate::infrastructure::local::camera_capture_hub::acquire_if_current(
                Some(id),
                is_current,
            )?,
        ),
        _ => video
            .start_capture(VideoCaptureRequest {
                source,
                frames_per_second: 30,
                queue_capacity: 2,
            })
            .map_err(|error| error.to_string())?,
    };
    let startup_deadline = StdInstant::now() + Duration::from_secs(5);
    let first_frame = loop {
        if !is_current() {
            let _ = capture.stop();
            return Err("video capture was cancelled".into());
        }
        if let Some(frame) = capture
            .try_next_frame()
            .map_err(|error| error.to_string())?
        {
            break (frame, StdInstant::now());
        }
        if StdInstant::now() >= startup_deadline {
            let _ = capture.stop();
            return Err(String::from("video source did not provide a frame in time"));
        }
        thread::sleep(Duration::from_millis(2));
    };
    let encoder = match open_local_video_encoder(
        kind,
        generation,
        &first_frame.0,
        video_effects_enabled,
        None,
        None,
    ) {
        Ok(encoder) => encoder,
        Err(error) => {
            let _ = capture.stop();
            return Err(error);
        }
    };
    Ok((capture, first_frame.0, first_frame.1, encoder))
}

pub(in crate::application::meeting_call) fn length_prefixed_h264_to_annex_b(
    data: &[u8],
    length_bytes: u8,
) -> Result<Bytes, String> {
    let prefix_len = usize::from(length_bytes);
    if !(1..=4).contains(&prefix_len) {
        return Err(String::from(
            "encoder returned an invalid H.264 NAL length size",
        ));
    }
    let mut annex_b = bytes::BytesMut::with_capacity(data.len() + 32);
    let mut cursor = 0;
    while cursor < data.len() {
        if data.len() - cursor < prefix_len {
            return Err(String::from("truncated H.264 NAL length prefix"));
        }
        let mut nalu_len = 0_usize;
        for byte in &data[cursor..cursor + prefix_len] {
            nalu_len = nalu_len
                .checked_mul(256)
                .and_then(|length| length.checked_add(usize::from(*byte)))
                .ok_or_else(|| String::from("H.264 NAL length overflow"))?;
        }
        cursor += prefix_len;
        let end = cursor
            .checked_add(nalu_len)
            .filter(|end| *end <= data.len())
            .ok_or_else(|| String::from("truncated H.264 NAL unit"))?;
        if nalu_len == 0 {
            return Err(String::from("encoder returned an empty H.264 NAL unit"));
        }
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(&data[cursor..end]);
        cursor = end;
    }
    if annex_b.is_empty() {
        return Err(String::from("encoder returned an empty H.264 access unit"));
    }
    Ok(annex_b.freeze())
}
