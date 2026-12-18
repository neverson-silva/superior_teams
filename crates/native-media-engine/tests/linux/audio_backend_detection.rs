use superiorteams_media_platform::{AudioServer, select_linux_audio_backend};

#[test]
fn audio_backend_priority_is_native_pipewire_then_jack_and_alsa() {
    assert_eq!(
        select_linux_audio_backend(true, true, true),
        Some(AudioServer::PipeWireNative)
    );
    assert_eq!(
        select_linux_audio_backend(false, true, true),
        Some(AudioServer::Jack)
    );
    assert_eq!(
        select_linux_audio_backend(false, false, true),
        Some(AudioServer::Alsa)
    );
    assert_eq!(select_linux_audio_backend(false, false, false), None);
}
