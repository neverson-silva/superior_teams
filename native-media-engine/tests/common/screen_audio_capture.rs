use std::{cell::Cell, io, rc::Rc};

use superiorteams_media_application::{
    AudioCaptureSessionPort, ManagedMediaSessionPort, ScreenCapturePort, ScreenCaptureSessionPort,
    ScreenSharingService, SystemAudioCapturePort,
};
use superiorteams_media_core::{
    audio::{AudioBlockMetadata, AudioFormat},
    clock::TimestampClockDomain,
    frame::{PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout},
    session::SessionState,
};

#[derive(Default)]
struct Counters {
    screen_stops: Cell<usize>,
    audio_starts: Cell<usize>,
    audio_stops: Cell<usize>,
    fail_audio_start: Cell<bool>,
    fail_audio_stop: Cell<bool>,
}

#[derive(Clone, Default)]
struct FixtureAdapter(Rc<Counters>);

struct FixtureScreen(Rc<Counters>);
struct FixtureSystemAudio(Rc<Counters>);

impl ScreenCapturePort for FixtureAdapter {
    type Request = ();
    type Session = FixtureScreen;
    type Error = io::Error;

    fn start_screen_capture(&self, (): Self::Request) -> Result<Self::Session, Self::Error> {
        Ok(FixtureScreen(Rc::clone(&self.0)))
    }
}

impl SystemAudioCapturePort for FixtureAdapter {
    type Request = ();
    type Session = FixtureSystemAudio;
    type Error = io::Error;

    fn start_system_audio(&self, (): Self::Request) -> Result<Self::Session, Self::Error> {
        self.0.audio_starts.set(self.0.audio_starts.get() + 1);
        if self.0.fail_audio_start.get() {
            Err(io::Error::other("injected process-tap startup failure"))
        } else {
            Ok(FixtureSystemAudio(Rc::clone(&self.0)))
        }
    }
}

impl ManagedMediaSessionPort for FixtureScreen {
    type Metrics = ();
    type Error = io::Error;

    fn metrics(&self) -> Self::Metrics {}

    fn stop(&mut self) -> Result<(), Self::Error> {
        self.0.screen_stops.set(self.0.screen_stops.get() + 1);
        Ok(())
    }
}

impl ScreenCaptureSessionPort for FixtureScreen {
    type Source = &'static str;

    fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, Self::Error> {
        Ok(None)
    }

    fn source(&self) -> &Self::Source {
        &"fixture-display"
    }
}

impl ManagedMediaSessionPort for FixtureSystemAudio {
    type Metrics = ();
    type Error = io::Error;

    fn metrics(&self) -> Self::Metrics {}

    fn stop(&mut self) -> Result<(), Self::Error> {
        self.0.audio_stops.set(self.0.audio_stops.get() + 1);
        if self.0.fail_audio_stop.get() {
            Err(io::Error::other("injected process-tap cleanup failure"))
        } else {
            Ok(())
        }
    }
}

impl AudioCaptureSessionPort for FixtureSystemAudio {
    type Block = ();

    fn format(&self) -> Option<AudioFormat> {
        AudioFormat::new(48_000, 2).ok()
    }

    fn try_next_block(&mut self) -> Option<Self::Block> {
        None
    }
}

#[test]
fn failed_system_audio_start_rolls_back_the_started_screen_stream() {
    let adapter = FixtureAdapter::default();
    adapter.0.fail_audio_start.set(true);
    let service = ScreenSharingService::new(adapter.clone(), ());

    let result = service.start_capture_with_system_audio(&adapter, "share", (), ());

    assert!(matches!(
        result,
        Err(superiorteams_media_application::ScreenAudioCaptureStartError::AudioAdapter {
            source,
            cleanup: None,
        }) if source.to_string() == "injected process-tap startup failure"
    ));
    assert_eq!(adapter.0.audio_starts.get(), 1);
    assert_eq!(adapter.0.screen_stops.get(), 1);
}

#[test]
fn combined_share_keeps_native_formats_and_attempts_both_stops() {
    let adapter = FixtureAdapter::default();
    adapter.0.fail_audio_stop.set(true);
    let service = ScreenSharingService::new(adapter.clone(), ());
    let mut share = service
        .start_capture_with_system_audio(&adapter, "share", (), ())
        .unwrap();

    assert_eq!(share.screen().screen_source(), &"fixture-display");
    assert_eq!(
        share.system_audio_format(),
        AudioFormat::new(48_000, 2).ok()
    );
    let stopped = share.stop().unwrap_err();

    assert!(stopped.audio.is_some());
    assert!(stopped.screen.is_none());
    assert_eq!(adapter.0.audio_stops.get(), 1);
    assert_eq!(adapter.0.screen_stops.get(), 1);
}

#[test]
fn combined_share_can_stop_system_audio_without_stopping_screen_capture() {
    let adapter = FixtureAdapter::default();
    let service = ScreenSharingService::new(adapter.clone(), ());
    let mut share = service
        .start_capture_with_system_audio(&adapter, "share", (), ())
        .unwrap();

    share
        .system_audio_mut()
        .stop()
        .expect("the audio track should stop independently");

    assert_eq!(share.system_audio().state(), SessionState::Stopped);
    assert_eq!(share.screen().state(), SessionState::Running);
    assert_eq!(adapter.0.audio_stops.get(), 1);
    assert_eq!(adapter.0.screen_stops.get(), 0);

    share
        .stop()
        .expect("the remaining screen stream should stop");
    assert_eq!(adapter.0.audio_stops.get(), 1);
    assert_eq!(adapter.0.screen_stops.get(), 1);
}

#[test]
fn combined_share_reports_skew_for_explicitly_paired_common_clock_timestamps() {
    let adapter = FixtureAdapter::default();
    let service = ScreenSharingService::new(adapter.clone(), ());
    let mut share = service
        .start_capture_with_system_audio(&adapter, "share", (), ())
        .unwrap();
    let domain = TimestampClockDomain::SystemMonotonic;
    let audio = AudioBlockMetadata {
        sequence: 1,
        timestamp_ns: 15_000_000,
        clock_domain: domain,
        format: AudioFormat::new(48_000, 2).unwrap(),
        frames_per_channel: 480,
    };
    let screen = VideoFrameMetadata {
        sequence: 1,
        timestamp_ns: 12_000_000,
        clock_domain: domain,
        format: VideoFormat {
            pixel_format: PixelFormat::Gray8,
            width: 2,
            height: 2,
            planes: vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: 2,
                rows: 2,
            }],
            colorimetry: Default::default(),
            bit_depth: 8,
        },
    };

    let observation = share.observe_synchronization_pair(audio, &screen).unwrap();
    assert_eq!(observation.signed_skew_ns, 3_000_000);
    assert_eq!(share.synchronization_metrics().samples, 1);
    share.stop().unwrap();
}
