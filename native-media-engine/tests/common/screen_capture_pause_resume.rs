use std::{cell::Cell, io, rc::Rc};

use superiorteams_media_application::{
    ManagedMediaSessionControlError, ManagedMediaSessionPort, ScreenCapturePausePort,
    ScreenCapturePort, ScreenCaptureSessionPort, ScreenSharingService,
};
use superiorteams_media_core::{frame::VideoFrame, session::SessionState};

#[derive(Default)]
struct Counters {
    pauses: Cell<usize>,
    resumes: Cell<usize>,
    stops: Cell<usize>,
    polls: Cell<usize>,
    fail_next_resume: Cell<bool>,
}

#[derive(Clone, Default)]
struct FixtureAdapter(Rc<Counters>);

struct FixtureCapture(Rc<Counters>);

impl ScreenCapturePort for FixtureAdapter {
    type Request = ();
    type Session = FixtureCapture;
    type Error = io::Error;

    fn start_screen_capture(&self, _request: Self::Request) -> Result<Self::Session, Self::Error> {
        Ok(FixtureCapture(Rc::clone(&self.0)))
    }
}

impl ManagedMediaSessionPort for FixtureCapture {
    type Metrics = usize;
    type Error = io::Error;

    fn metrics(&self) -> Self::Metrics {
        self.0.polls.get()
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        self.0.stops.set(self.0.stops.get() + 1);
        Ok(())
    }
}

impl ScreenCaptureSessionPort for FixtureCapture {
    type Source = &'static str;

    fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, Self::Error> {
        self.0.polls.set(self.0.polls.get() + 1);
        Ok(None)
    }

    fn source(&self) -> &Self::Source {
        &"fixture"
    }
}

impl ScreenCapturePausePort for FixtureCapture {
    fn pause(&mut self) -> Result<(), Self::Error> {
        self.0.pauses.set(self.0.pauses.get() + 1);
        Ok(())
    }

    fn resume(&mut self) -> Result<(), Self::Error> {
        self.0.resumes.set(self.0.resumes.get() + 1);
        if self.0.fail_next_resume.replace(false) {
            return Err(io::Error::other("injected resume failure"));
        }
        Ok(())
    }
}

#[test]
fn managed_screen_capture_pause_resume_is_idempotent_and_gates_frames() {
    let adapter = FixtureAdapter::default();
    let counters = Rc::clone(&adapter.0);
    let service = ScreenSharingService::new(adapter, ());
    let mut capture = service.start_capture("screen-share", ()).unwrap();

    assert_eq!(capture.state(), SessionState::Running);
    capture.resume().unwrap();
    assert_eq!(counters.resumes.get(), 0);

    capture.pause().unwrap();
    assert_eq!(capture.state(), SessionState::Paused);
    capture.pause().unwrap();
    assert_eq!(counters.pauses.get(), 1);
    assert!(capture.try_next_screen_frame().unwrap().is_none());
    assert_eq!(counters.polls.get(), 0);

    capture.resume().unwrap();
    assert_eq!(capture.state(), SessionState::Running);
    capture.resume().unwrap();
    assert_eq!(counters.resumes.get(), 1);
    assert!(capture.try_next_screen_frame().unwrap().is_none());
    assert_eq!(counters.polls.get(), 1);

    capture.stop().unwrap();
    assert_eq!(capture.state(), SessionState::Stopped);
    assert_eq!(counters.stops.get(), 1);
}

#[test]
fn failed_resume_preserves_error_and_allows_a_bounded_retry() {
    let adapter = FixtureAdapter::default();
    let counters = Rc::clone(&adapter.0);
    counters.fail_next_resume.set(true);
    let service = ScreenSharingService::new(adapter, ());
    let mut capture = service.start_capture("screen-share", ()).unwrap();
    capture.pause().unwrap();

    let result = capture.resume();
    assert!(matches!(
        result,
        Err(ManagedMediaSessionControlError::Adapter(error))
            if error.to_string() == "injected resume failure"
    ));
    assert_eq!(capture.state(), SessionState::Paused);
    capture.resume().unwrap();
    assert_eq!(capture.state(), SessionState::Running);
    capture.stop().unwrap();
    assert_eq!(capture.state(), SessionState::Stopped);
    assert_eq!(counters.stops.get(), 1);
}
