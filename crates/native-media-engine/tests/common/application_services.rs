use std::cell::Cell;
use std::io;
use std::rc::Rc;

use superiorteams_media_application::{
    CameraCapturePort, CameraCaptureSessionPort, CameraCaptureStartError, CapabilityDiscoveryPort,
    ManagedMediaSessionPort, VideoFrameCaptureSessionPort,
};
use superiorteams_media_core::{
    capability::CapabilityReport, frame::VideoFrame, session::SessionState,
};
use superiorteams_media_engine::MediaEngine;

#[path = "support/managed_session.rs"]
mod managed_session;

#[derive(Clone, Default)]
struct FixtureAdapter {
    starts: Rc<Cell<usize>>,
    stops: Rc<Cell<usize>>,
}

struct FixtureCapture {
    stops: Rc<Cell<usize>>,
    fail_first_stop: bool,
}

impl CapabilityDiscoveryPort for FixtureAdapter {
    fn collect_host_report(&self) -> CapabilityReport {
        CapabilityReport::new("fixture", "fixture")
    }
}

impl CameraCapturePort for FixtureAdapter {
    type Request = Option<bool>;
    type Session = FixtureCapture;
    type Error = io::Error;

    fn start_camera(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        self.starts.set(self.starts.get() + 1);
        let fail_first_stop = request.ok_or_else(|| io::Error::other("camera unavailable"))?;
        Ok(FixtureCapture {
            stops: Rc::clone(&self.stops),
            fail_first_stop,
        })
    }
}

impl ManagedMediaSessionPort for FixtureCapture {
    type Metrics = usize;
    type Error = io::Error;

    fn metrics(&self) -> usize {
        self.stops.get()
    }

    fn stop(&mut self) -> Result<(), io::Error> {
        self.stops.set(self.stops.get() + 1);
        if std::mem::take(&mut self.fail_first_stop) {
            return Err(io::Error::other("first stop failed"));
        }
        Ok(())
    }
}

impl VideoFrameCaptureSessionPort for FixtureCapture {
    fn try_next_frame(&self) -> Option<VideoFrame> {
        None
    }
}

impl CameraCaptureSessionPort for FixtureCapture {}

#[test]
fn composition_injects_adapter_into_diagnostics_and_camera_services() {
    let adapter = FixtureAdapter::default();
    let stops = Rc::clone(&adapter.stops);
    let engine = MediaEngine::with_adapters(adapter);
    assert_eq!(
        engine.diagnostics().discover_capabilities().platform,
        "fixture"
    );

    let mut capture = engine.camera().start_capture("test", Some(false)).unwrap();
    assert_eq!(capture.id(), "test");
    assert_eq!(capture.state(), SessionState::Running);
    managed_session::assert_stops_idempotently(&mut capture);
    assert_eq!(capture.metrics(), 1);
    drop(capture);
    assert_eq!(stops.get(), 1);
}

#[test]
fn failed_stop_remains_retryable_and_drop_releases_the_session() {
    let adapter = FixtureAdapter::default();
    let stops = Rc::clone(&adapter.stops);
    let engine = MediaEngine::with_adapters(adapter);
    let mut capture = engine.camera().start_capture("test", Some(true)).unwrap();
    assert!(capture.stop().is_err());
    assert_eq!(capture.state(), SessionState::Failed);
    drop(capture);
    assert_eq!(stops.get(), 2);
}

#[test]
fn preserves_adapter_start_error_without_creating_a_session() {
    let adapter = FixtureAdapter::default();
    let stops = Rc::clone(&adapter.stops);
    let engine = MediaEngine::with_adapters(adapter);
    let result = engine.camera().start_capture("test", None);
    assert!(matches!(
        result,
        Err(CameraCaptureStartError::Adapter(error)) if error.to_string() == "camera unavailable"
    ));
    assert_eq!(stops.get(), 0);
}
