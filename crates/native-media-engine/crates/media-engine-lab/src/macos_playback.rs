use std::time::{Duration, Instant};

use superiorteams_media_engine::host::{
    MacAudioPlaybackBufferUnavailable, MacAudioPlaybackSubmitError,
};
use superiorteams_media_engine::{MacAudioPlaybackConfig, MediaEngine};

pub fn run_audio_playback(seconds: u64) -> Result<(), String> {
    let mut playback = MediaEngine::for_host()
        .audio()
        .start_playback("lab-audio-playback", MacAudioPlaybackConfig::default())
        .map_err(|error| error.to_string())?;
    let format = playback.playback_format();
    let sample_rate = format.sample_rate_hz();
    let channels = usize::from(format.channels());
    let target_frames = u64::from(sample_rate)
        .checked_mul(seconds)
        .ok_or_else(|| "requested playback duration is too large".to_owned())?;
    let frames_per_buffer = playback.maximum_frames_per_buffer().min(1024);
    let mut generated_frames = 0_u64;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(seconds.saturating_add(3)))
        .ok_or_else(|| "requested playback deadline is too large".to_owned())?;

    while generated_frames < target_frames {
        if Instant::now() >= deadline {
            let _ = playback.stop();
            return Err(format!(
                "playback producer timed out after generating {generated_frames} of {target_frames} frames"
            ));
        }
        let mut buffer = match playback.try_acquire_buffer() {
            Ok(buffer) => buffer,
            Err(MacAudioPlaybackBufferUnavailable::PoolEmpty) => {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(MacAudioPlaybackBufferUnavailable::Stopped) => {
                return Err(
                    "CoreAudio playback stopped while generating the diagnostic tone".into(),
                );
            }
        };

        let frame_count = (target_frames - generated_frames).min(frames_per_buffer as u64) as usize;
        let samples = buffer.samples_mut();
        let amplitude = 0.08_f32;
        for frame_offset in 0..frame_count {
            let absolute_frame = generated_frames + frame_offset as u64;
            let phase =
                std::f64::consts::TAU * 440.0 * absolute_frame as f64 / f64::from(sample_rate);
            let sample = (phase.sin() as f32) * amplitude;
            let start = frame_offset * channels;
            samples[start..start + channels].fill(sample);
        }

        match buffer.submit(frame_count) {
            Ok(_) => generated_frames += frame_count as u64,
            Err(MacAudioPlaybackSubmitError::QueueFull) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => {
                return Err(format!("could not submit diagnostic tone buffer: {error}"));
            }
        }
    }

    while playback.metrics().frames_from_queue < target_frames && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let metrics = playback.metrics();
    playback.stop().map_err(|error| error.to_string())?;

    println!(
        "CoreAudio output: {} Hz, {} channel(s)",
        format.sample_rate_hz(),
        format.channels()
    );
    println!("Diagnostic tone: 440 Hz, amplitude 0.08");
    println!("Frames queued: {generated_frames}");
    println!("Frames rendered from queue: {}", metrics.frames_from_queue);
    println!("Blocks rendered: {}", metrics.blocks_rendered);
    println!("Frames silenced on underrun: {}", metrics.frames_silenced);
    println!("Queue underruns: {}", metrics.queue_underflows);
    println!("Queue overflows: {}", metrics.queue_overflows);
    println!("Producer buffer starvation: {}", metrics.buffer_starvations);
    println!("Invalid output buffers: {}", metrics.invalid_output_buffers);
    println!("Oversized callbacks: {}", metrics.oversized_callbacks);
    println!("Last render status: {}", metrics.last_render_status);

    if metrics.frames_from_queue < target_frames {
        return Err(format!(
            "CoreAudio rendered {} of {target_frames} queued frames before the deadline",
            metrics.frames_from_queue
        ));
    }
    Ok(())
}
