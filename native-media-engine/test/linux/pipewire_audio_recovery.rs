#![cfg(target_os = "linux")]

use superiorteams_media_core::linux::{
    MAX_PIPEWIRE_AUDIO_RECOVERIES, PipeWireAudioRecoveryAction, choose_pipewire_audio_recovery,
};

#[test]
fn interrupted_active_audio_stream_reconnects_once() {
    assert_eq!(MAX_PIPEWIRE_AUDIO_RECOVERIES, 1);
    assert_eq!(
        choose_pipewire_audio_recovery(true, 0),
        PipeWireAudioRecoveryAction::ReconnectStream
    );
    assert_eq!(
        choose_pipewire_audio_recovery(true, 1),
        PipeWireAudioRecoveryAction::Stop
    );
}

#[test]
fn setup_or_initial_negotiation_failure_does_not_retry() {
    assert_eq!(
        choose_pipewire_audio_recovery(false, 0),
        PipeWireAudioRecoveryAction::Stop
    );
}

#[test]
fn excessive_recovery_count_stops_without_wrapping() {
    assert_eq!(
        choose_pipewire_audio_recovery(true, u8::MAX),
        PipeWireAudioRecoveryAction::Stop
    );
}
