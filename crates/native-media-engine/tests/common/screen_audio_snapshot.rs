use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use superiorteams_media_application::{
    AudioCaptureSessionPort, ManagedMediaSessionPort, ScreenCaptureSnapshotPort,
    ScreenSharingService, SystemAudioCapturePort,
};
use superiorteams_media_core::audio::AudioFormat;

#[derive(Default)]
struct Counters {
    starts: AtomicUsize,
    stops: AtomicUsize,
}

#[derive(Clone, Default)]
struct FixtureAdapter(Arc<Counters>);

struct FixtureAudio(Arc<Counters>, u64);

impl ScreenCaptureSnapshotPort<Duration> for FixtureAdapter {
    type Output = u64;
    type Error = io::Error;

    fn capture_screen_snapshot(&self, duration: Duration) -> Result<Self::Output, Self::Error> {
        if duration == Duration::ZERO {
            return Err(io::Error::other("zero-length screenshot"));
        }
        thread::sleep(Duration::from_millis(25));
        Ok(1920 * 1080)
    }
}

impl SystemAudioCapturePort for FixtureAdapter {
    type Request = ();
    type Session = FixtureAudio;
    type Error = io::Error;

    fn start_system_audio(&self, (): Self::Request) -> Result<Self::Session, Self::Error> {
        self.0.starts.fetch_add(1, Ordering::Relaxed);
        Ok(FixtureAudio(Arc::clone(&self.0), 0))
    }
}

impl ManagedMediaSessionPort for FixtureAudio {
    type Metrics = usize;
    type Error = io::Error;

    fn metrics(&self) -> Self::Metrics {
        self.1 as usize
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        self.0.stops.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

impl AudioCaptureSessionPort for FixtureAudio {
    type Block = u64;

    fn format(&self) -> Option<AudioFormat> {
        AudioFormat::new(48_000, 2).ok()
    }

    fn try_next_block(&mut self) -> Option<Self::Block> {
        self.1 = self.1.saturating_add(1);
        Some(self.1)
    }
}

#[test]
fn snapshot_drains_audio_concurrently_and_keeps_a_bounded_tail() {
    let adapter = FixtureAdapter::default();
    let service = ScreenSharingService::new(adapter.clone(), adapter.clone());
    let result = service
        .capture_snapshot_with_system_audio(&adapter, "snapshot", Duration::from_secs(1), (), 4)
        .unwrap();

    assert_eq!(result.screen, 1920 * 1080);
    assert_eq!(result.audio_blocks.len(), 4);
    assert!(result.audio_blocks_dropped > 0);
    assert!(result.audio_blocks.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(adapter.0.starts.load(Ordering::Relaxed), 1);
    assert_eq!(adapter.0.stops.load(Ordering::Relaxed), 1);
}

#[test]
fn snapshot_failure_stops_the_already_started_audio_session() {
    let adapter = FixtureAdapter::default();
    let service = ScreenSharingService::new(adapter.clone(), adapter.clone());
    let error = service
        .capture_snapshot_with_system_audio(&adapter, "snapshot", Duration::ZERO, (), 4)
        .unwrap_err();

    assert!(matches!(
        error,
        superiorteams_media_application::ScreenAudioSnapshotError::ScreenAdapter {
            source,
            cleanup: None,
        } if source.to_string() == "zero-length screenshot"
    ));
    assert_eq!(adapter.0.stops.load(Ordering::Relaxed), 1);
}

#[test]
fn snapshot_requires_a_nonzero_audio_ring_before_starting_audio() {
    let adapter = FixtureAdapter::default();
    let service = ScreenSharingService::new(adapter.clone(), adapter.clone());
    assert!(matches!(
        service.capture_snapshot_with_system_audio(
            &adapter,
            "snapshot",
            Duration::from_secs(1),
            (),
            0,
        ),
        Err(superiorteams_media_application::ScreenAudioSnapshotError::ZeroAudioBlockCapacity)
    ));
    assert_eq!(adapter.0.starts.load(Ordering::Relaxed), 0);
}
