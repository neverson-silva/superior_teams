//! Network and speaking quality measurements used by the call runtime.
use super::*;

/// Produces a coarse display tier from measured inbound RTP loss and jitter.
/// The thresholds are application heuristics, not Microsoft's proprietary
/// connection-quality score.
pub(super) fn network_quality_level(
    jitter_ms: Option<f32>,
    packet_loss_percent: Option<f32>,
) -> Option<u8> {
    let jitter = jitter_ms.filter(|value| value.is_finite() && *value >= 0.0);
    let loss = packet_loss_percent.filter(|value| value.is_finite() && *value >= 0.0);
    if jitter.is_none() && loss.is_none() {
        return None;
    }
    let jitter = jitter.unwrap_or(0.0);
    let loss = loss.unwrap_or(0.0);
    Some(if loss >= 8.0 || jitter >= 100.0 {
        1
    } else if loss >= 3.0 || jitter >= 50.0 {
        2
    } else if loss >= 1.0 || jitter >= 30.0 {
        3
    } else {
        4
    })
}

pub(super) fn aggregate_network_quality(
    metrics: impl IntoIterator<Item = (Option<f32>, Option<f32>)>,
) -> Option<u8> {
    metrics
        .into_iter()
        .filter_map(|(jitter, loss)| network_quality_level(jitter, loss))
        .min()
}

pub(super) fn measured_bitrate_kbps(
    current_bytes: u64,
    previous_bytes: u64,
    elapsed: Duration,
) -> Option<u32> {
    let byte_delta = current_bytes.checked_sub(previous_bytes)?;
    let elapsed_seconds = elapsed.as_secs_f64();
    if !elapsed_seconds.is_finite() || elapsed_seconds <= 0.0 {
        return None;
    }
    let bitrate_kbps = byte_delta as f64 * 8.0 / elapsed_seconds / 1_000.0;
    (bitrate_kbps.is_finite() && bitrate_kbps <= f64::from(u32::MAX))
        .then_some(bitrate_kbps.round() as u32)
}

pub(super) fn remote_voice_activity_allowed(
    muted: Option<bool>,
    voice_detected: Option<bool>,
) -> bool {
    muted != Some(true) && voice_detected == Some(true)
}

pub(super) fn remote_voice_activity_from_level(
    muted: Option<bool>,
    audio_level: Option<crate::infrastructure::remote::meeting_rtc::RemoteAudioLevel>,
) -> (bool, bool) {
    let Some(audio_level) = audio_level else {
        return (false, false);
    };
    if remote_voice_activity_allowed(muted, Some(audio_level.voice)) {
        return (true, false);
    }
    if muted == Some(false) && audio_level.level <= REMOTE_SPEAKING_LEVEL_THRESHOLD {
        return (true, true);
    }
    (false, false)
}

pub(super) fn local_voice_activity_detected(
    microphone_enabled: bool,
    voice_detected: Option<bool>,
    microphone_rms: Option<f32>,
) -> bool {
    microphone_enabled && captured_voice_activity_detected(voice_detected, microphone_rms)
}

pub(super) fn captured_voice_activity_detected(
    voice_detected: Option<bool>,
    microphone_rms: Option<f32>,
) -> bool {
    voice_detected.unwrap_or_else(|| {
        microphone_rms.is_some_and(|rms| rms.is_finite() && rms >= LOCAL_SPEAKING_RMS_THRESHOLD)
    })
}

pub(super) fn should_publish_participant_preview(
    last: &mut Option<StdInstant>,
    now: StdInstant,
) -> bool {
    if last.is_none_or(|previous| {
        now.saturating_duration_since(previous) >= PARTICIPANT_PREVIEW_INTERVAL
    }) {
        *last = Some(now);
        true
    } else {
        false
    }
}

pub(super) fn request_camera_keyframe_at_most_once_per_second(
    worker: Option<&LocalVideoWorker>,
    last_request_at: &mut Option<StdInstant>,
) {
    let now = StdInstant::now();
    if let Some(worker) = worker
        && last_request_at.is_none_or(|previous| {
            now.saturating_duration_since(previous) >= Duration::from_secs(1)
        })
    {
        worker.request_keyframe();
        *last_request_at = Some(now);
    }
}
