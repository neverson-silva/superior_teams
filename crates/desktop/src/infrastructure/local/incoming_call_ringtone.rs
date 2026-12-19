//! One cancelable playout session per incoming call, using the native media
//! engine's bounded output on macOS/Linux and WinMM notification sound on Windows.
use std::{
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};

pub(crate) struct IncomingRingtone {
    pub call_id: String,
    stop: Sender<()>,
}
impl IncomingRingtone {
    pub fn start(call_id: String, speaker: Option<String>) -> Self {
        let (stop, stopped) = mpsc::channel();
        crate::app_backend::runtime_handle().spawn_blocking(move || {
            if let Err(error) = play(stopped, speaker) {
                eprintln!("[incoming-call] ringtone unavailable: {error}");
            }
        });
        Self { call_id, stop }
    }
}
impl Drop for IncomingRingtone {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}
fn sample(frame: u64, rate: f32) -> f32 {
    if rate <= 0.0 {
        return 0.0;
    }
    let cycle = (frame as f32 / rate) % 2.4;
    // Melodic Teams-style incoming ringtone motif (E5 -> G#5 -> B5 -> E6) with warm overtone.
    const MOTIF: [(f32, f32, f32); 4] = [
        (0.00, 0.24, 659.25),
        (0.18, 0.24, 830.61),
        (0.36, 0.24, 987.77),
        (0.54, 0.42, 1318.51),
    ];
    let mut sum = 0.0_f32;
    for (start, dur, freq) in MOTIF {
        let local = cycle - start;
        if local < 0.0 || local > dur {
            continue;
        }
        let attack = (local / 0.012).min(1.0);
        let decay = (-local * 6.5 / dur).exp();
        let tail = ((dur - local) / 0.030).clamp(0.0, 1.0);
        let env = attack * decay * tail;
        let fund = (local * freq * std::f32::consts::TAU).sin();
        let overtone = (local * freq * 2.0 * std::f32::consts::TAU).sin() * 0.20;
        sum += (fund + overtone) * 0.14 * env;
    }
    sum.clamp(-0.85, 0.85)
}
#[cfg(target_os = "macos")]
fn play(stopped: Receiver<()>, speaker: Option<String>) -> Result<(), String> {
    use superiorteams_media_engine::{MacAudioPlaybackConfig, NativeMediaEngine};
    let engine = NativeMediaEngine::for_host();
    let base_config = || MacAudioPlaybackConfig::new(3, 1024).map_err(|e| e.to_string());
    let mut config = base_config()?;
    let custom_device = speaker.as_deref().and_then(|id| {
        id.strip_prefix("coreaudio:")
            .unwrap_or(id)
            .parse::<u32>()
            .ok()
    });
    if let Some(id) = custom_device {
        config = config.with_device_id(id);
    }
    let mut session = match engine
        .audio()
        .start_playback("incoming-call-ringtone", config)
    {
        Ok(session) => session,
        Err(_) if custom_device.is_some() => engine
            .audio()
            .start_playback("incoming-call-ringtone", base_config()?)
            .map_err(|e| e.to_string())?,
        Err(error) => return Err(error.to_string()),
    };
    let format = session.playback_format();
    let rate = format.sample_rate_hz() as f32;
    let channels = usize::from(format.channels());
    let frames = (rate / 100.) as usize;
    let mut frame = 0;
    while matches!(
        stopped.recv_timeout(Duration::from_millis(10)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ) {
        if let Ok(mut buffer) = session.try_acquire_buffer() {
            let frames = frames.min(buffer.maximum_frames_per_channel());
            let mut next_frame = frame;
            for output in buffer.samples_mut()[..frames * channels].chunks_exact_mut(channels) {
                output.fill(sample(next_frame, rate));
                next_frame += 1;
            }
            match buffer.submit(frames) {
                Ok(_) => frame = next_frame,
                Err(error) if error.to_string().contains("queue is full") => {}
                Err(error) => return Err(error.to_string()),
            }
        }
    }
    session.stop().map_err(|e| e.to_string())?;
    Ok(())
}
#[cfg(target_os = "linux")]
fn play(stopped: Receiver<()>, speaker: Option<String>) -> Result<(), String> {
    use superiorteams_media_engine::{InterleavedAudioPlaybackSessionPort, NativeMediaEngine};
    let engine = NativeMediaEngine::for_host();
    let mut session = engine
        .audio()
        .start_playback("incoming-call-ringtone", speaker)
        .map_err(|e| e.to_string())?;
    let mut samples = vec![0.; 960];
    let mut frame = 0;
    while matches!(
        stopped.recv_timeout(Duration::from_millis(10)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ) {
        for stereo in samples.chunks_exact_mut(2) {
            stereo.fill(sample(frame, 48_000.));
            frame += 1;
        }
        session
            .native()
            .try_submit_interleaved(&samples)
            .map_err(|e| e.to_string())?;
    }
    session.stop().map_err(|e| e.to_string())?;
    Ok(())
}
#[cfg(target_os = "windows")]
fn play(stopped: Receiver<()>, _: Option<String>) -> Result<(), String> {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut core::ffi::c_void, flags: u32) -> i32;
    }
    let alias = "RingIn\0".encode_utf16().collect::<Vec<_>>();
    // SND_ALIAS | SND_ASYNC | SND_LOOP | SND_NODEFAULT. No capture is opened.
    let result = unsafe { PlaySoundW(alias.as_ptr(), std::ptr::null_mut(), 0x10000 | 1 | 8 | 2) };
    if result == 0 {
        return Err("Windows ringtone is unavailable".into());
    }
    let _ = stopped.recv();
    unsafe {
        PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
    }
    Ok(())
}
