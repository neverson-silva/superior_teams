use superiorteams_media_platform::linux_model::AudioServer;
use superiorteams_media_platform::{classify_linux_pulse_server, select_linux_audio_backend};

#[test]
fn pulse_protocol_server_identity_distinguishes_pipewire_compatibility() {
    assert_eq!(
        classify_linux_pulse_server(Some("PulseAudio (on PipeWire 1.4.0)"), Some("17.0")),
        AudioServer::PipeWirePulse
    );
    assert_eq!(
        classify_linux_pulse_server(Some("pulseaudio"), Some("17.0")),
        AudioServer::PulseAudio
    );
    assert_eq!(
        classify_linux_pulse_server(Some("Other audio daemon"), Some("1.0")),
        AudioServer::PulseCompatible
    );
    assert_eq!(
        classify_linux_pulse_server(None, None),
        AudioServer::PulseCompatible
    );
}

#[test]
fn pipewire_identity_in_either_server_field_is_preserved() {
    assert_eq!(
        classify_linux_pulse_server(Some("unknown"), Some("PipeWire 1.2")),
        AudioServer::PipeWirePulse
    );
    assert_eq!(
        classify_linux_pulse_server(Some("Pulse Audio Server"), None),
        AudioServer::PulseAudio
    );
}

#[test]
fn audio_backend_fallback_priority_is_native_pipewire_then_pulse_jack_alsa() {
    assert_eq!(
        select_linux_audio_backend(true, Some(AudioServer::PulseAudio), true, true),
        Some(AudioServer::PipeWireNative)
    );
    assert_eq!(
        select_linux_audio_backend(false, Some(AudioServer::PipeWirePulse), true, true),
        Some(AudioServer::PipeWirePulse)
    );
    assert_eq!(
        select_linux_audio_backend(false, None, true, true),
        Some(AudioServer::Jack)
    );
    assert_eq!(
        select_linux_audio_backend(false, None, false, true),
        Some(AudioServer::Alsa)
    );
    assert_eq!(select_linux_audio_backend(false, None, false, false), None);
}
