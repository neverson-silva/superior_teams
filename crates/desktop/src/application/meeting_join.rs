//! UI-first meeting join orchestration.
//!
//! This module owns the *logical* state of one join attempt. It is pure: it
//! does not touch GPUI, the network or the media engine, so the ordering rules
//! below can be unit-tested.
//!
//! Ordering contract (enforced by [`JoinController`]):
//!
//! 1. `begin` captures an immutable [`JoinConfiguration`] and puts the attempt
//!    in [`MeetingLifecycle::Connecting`] with [`ConnectionPhase::NotStarted`].
//! 2. The UI renders the Connecting screen.
//! 3. Only `frame_presented` releases the first remote step
//!    ([`JoinStep::CreateMeeting`] or [`JoinStep::JoinMeeting`]). It can be
//!    called once per attempt, so no remote work can start before the UI had
//!    its chance to present the Connecting frame.
//! 4. Call observations then drive Lobby / InMeeting / Failed.
//!
//! Every method is keyed by the attempt id (or by the backend request id of the
//! attempt) so late answers from a cancelled or superseded attempt are ignored.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingInvitationInput {
    pub join_url: String,
    pub meeting_data_json: String,
}

/// Converts the join field in Calls into a validated Teams meeting target.
/// A public meeting URL remains opaque; meeting codes are sent to the existing
/// Teams resolve flow with the code and optional passcode.
pub fn parse_meeting_invitation_input(
    value: &str,
    passcode: &str,
) -> Result<MeetingInvitationInput, &'static str> {
    let value = value.trim();
    if value.is_empty() || value.len() > 16 * 1024 || value.chars().any(char::is_control) {
        return Err("meeting_input_invalid");
    }

    if let Ok(mut url) = url::Url::parse(value) {
        let public_code_link = url.path().starts_with("/meet/");
        let trusted_host = matches!(
            url.host_str(),
            Some("teams.microsoft.com" | "teams.cloud.microsoft")
        ) || (public_code_link && url.host_str() == Some("teams.live.com"));
        if url.scheme() != "https"
            || !trusted_host
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.fragment().is_some()
        {
            return Err("meeting_input_invalid");
        }

        if let Some(code) = url.path().strip_prefix("/meet/") {
            if code.is_empty()
                || code.len() > 128
                || !code
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            {
                return Err("meeting_input_invalid");
            }
            let code = code.to_owned();
            let supplied_passcode = normalize_meeting_passcode(passcode)?;
            let passcode = if supplied_passcode.is_empty() {
                url.query_pairs()
                    .find(|(key, _)| key == "p")
                    .map(|(_, value)| value.into_owned())
                    .unwrap_or_default()
            } else {
                supplied_passcode
            };
            if !passcode.is_empty() {
                url.query_pairs_mut().clear().append_pair("p", &passcode);
            }
            let meeting_data = serde_json::json!({
                "meetingCode": code,
                "passcode": if passcode.is_empty() { serde_json::Value::Null } else { serde_json::json!(passcode) },
                "meetingUrl": url.as_str(),
            });
            return Ok(MeetingInvitationInput {
                join_url: url.to_string(),
                meeting_data_json: meeting_data.to_string(),
            });
        }

        let segments = url
            .path_segments()
            .map(|segments| segments.collect::<Vec<_>>())
            .unwrap_or_default();
        let thread_is_valid = segments.get(2).is_some_and(|segment| {
            percent_encoding::percent_decode_str(segment)
                .decode_utf8()
                .is_ok_and(|thread| {
                    thread.starts_with("19:")
                        && thread.len() <= 2048
                        && (thread.ends_with("@thread.v2") || thread.ends_with("@thread.skype"))
                })
        });
        let message_is_valid = segments.get(3).is_some_and(|segment| {
            percent_encoding::percent_decode_str(segment)
                .decode_utf8()
                .is_ok_and(|message| {
                    !message.is_empty()
                        && message.len() <= 128
                        && !message.chars().any(char::is_control)
                })
        });
        if segments.len() != 4
            || segments[0] != "l"
            || segments[1] != "meetup-join"
            || !matches!(
                url.host_str(),
                Some("teams.microsoft.com" | "teams.cloud.microsoft")
            )
            || !thread_is_valid
            || !message_is_valid
        {
            return Err("meeting_input_invalid");
        }
        return Ok(MeetingInvitationInput {
            join_url: url.to_string(),
            meeting_data_json: "{}".into(),
        });
    }

    let digits = value
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .collect::<String>();
    if !(9..=16).contains(&digits.len()) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("meeting_input_invalid");
    }
    let (host, supported_range) = if matches!(digits.as_bytes()[0], b'2'..=b'4')
        || matches!(digits.get(..2), Some("90" | "91" | "92"))
    {
        ("teams.microsoft.com", true)
    } else if matches!(digits.get(..2), Some("93" | "94" | "95")) {
        ("teams.live.com", true)
    } else {
        ("", false)
    };
    if !supported_range {
        return Err("meeting_input_invalid");
    }
    let passcode = normalize_meeting_passcode(passcode)?;
    let mut url = url::Url::parse(&format!("https://{host}/meet/{digits}"))
        .map_err(|_| "meeting_input_invalid")?;
    if !passcode.is_empty() {
        url.query_pairs_mut().append_pair("p", &passcode);
    }
    let meeting_data = serde_json::json!({
        "meetingCode": digits,
        "passcode": if passcode.is_empty() { serde_json::Value::Null } else { serde_json::json!(passcode) },
        "meetingUrl": url.as_str(),
    });
    Ok(MeetingInvitationInput {
        join_url: url.to_string(),
        meeting_data_json: meeting_data.to_string(),
    })
}

fn normalize_meeting_passcode(value: &str) -> Result<String, &'static str> {
    if value.chars().any(char::is_control) {
        return Err("meeting_input_invalid");
    }
    let passcode = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    if passcode.len() > 128 || passcode.chars().any(char::is_control) {
        return Err("meeting_input_invalid");
    }
    Ok(passcode)
}

pub type JoinAttemptId = u64;

static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(1);

/// Allocates a process-unique attempt id. Called by the UI in the same turn as
/// the click, before any shared application state is touched.
pub fn next_attempt_id() -> JoinAttemptId {
    NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed)
}

/// Visual / user-facing lifecycle of a meeting window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeetingLifecycle {
    PreJoin,
    Connecting,
    WaitingInLobby,
    InMeeting,
    Reconnecting,
    Failed,
    Leaving,
    Closed,
}

/// Technical connection progress. It is independent from the visual state:
/// the UI is in `Connecting` while the phase is still `NotStarted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConnectionPhase {
    NotStarted,
    ResolvingMeeting,
    CreatingMeeting,
    JoiningMeeting,
    InitializingSignaling,
    NegotiatingMedia,
    Connected,
    Failed,
}

impl ConnectionPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::ResolvingMeeting => "resolving_meeting",
            Self::CreatingMeeting => "creating_meeting",
            Self::JoiningMeeting => "joining_meeting",
            Self::InitializingSignaling => "initializing_signaling",
            Self::NegotiatingMedia => "negotiating_media",
            Self::Connected => "connected",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinAudioMode {
    Computer,
    None,
    Phone,
}

impl JoinAudioMode {
    /// Mode string understood by the meeting backend.
    pub fn backend_mode(self) -> &'static str {
        match self {
            Self::Computer => "computer",
            Self::None => "none",
            Self::Phone => "phone",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinTarget {
    /// Meet Now: the room is created after the Connecting screen is presented.
    CreateInstant,
    /// Scheduled or existing meeting: only join, never create.
    Existing,
}

/// Immutable snapshot of everything the join needs. It is captured in the
/// click handler so nothing has to be read back from pre-join UI entities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinConfiguration {
    pub target: JoinTarget,
    pub meeting_title: String,
    pub join_url: String,
    pub meeting_data_json: String,
    pub camera_enabled: bool,
    pub camera_device_id: Option<String>,
    pub microphone_enabled: bool,
    pub microphone_device_id: Option<String>,
    pub speaker_device_id: Option<String>,
    pub audio_mode: JoinAudioMode,
    /// Remove the call's other endpoints after this device joins.
    pub transfer_other_devices: bool,
    /// `none`, `blur`, `custom` or a catalog id. The effect pipeline itself is
    /// shared engine state and is not reset by the join.
    pub background_choice: String,
    pub invite_on_join: bool,
    pub account_display_name: String,
}

/// Placeholders shown before device discovery completes. They are not real
/// device ids and must not reach the media engine.
pub fn normalize_device_id(id: Option<String>) -> Option<String> {
    id.filter(|id| {
        !id.is_empty()
            && !matches!(
                id.as_str(),
                "default-camera" | "default-microphone" | "default-speaker"
            )
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedMeeting {
    pub join_url: String,
    pub meeting_data_json: String,
    pub title: String,
}

/// Remote work released by [`JoinController`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinStep {
    CreateMeeting {
        title: String,
    },
    JoinMeeting {
        join_url: String,
        meeting_data_json: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinRejected {
    /// A previous attempt is still connecting or in the meeting.
    AlreadyInFlight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallStateKind {
    Starting,
    Connecting,
    Connected,
    Reconnecting,
    Leaving,
    Failed,
    Ended,
    Idle,
    Other,
}

impl CallStateKind {
    pub fn parse(state: &str) -> Self {
        match state {
            "starting" => Self::Starting,
            "connecting" => Self::Connecting,
            "connected" => Self::Connected,
            "reconnecting" => Self::Reconnecting,
            "leaving" => Self::Leaving,
            "failed" => Self::Failed,
            "ended" => Self::Ended,
            "idle" => Self::Idle,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallObservation {
    pub state: CallStateKind,
    /// The service said the local participant waits for admission.
    pub in_lobby: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinOutcome {
    /// Phase or lifecycle changed in a way the screen can show.
    LobbyEntered,
    /// The service admitted the participant and transport is connected.
    EnterMeeting,
    Failed,
    /// The meeting ended or the call dropped after it had started.
    MeetingEnded,
    Reconnecting,
    Reconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Milestone {
    ButtonClicked,
    ConfigurationCaptured,
    ConnectingEntered,
    ConnectingFirstFramePresented,
    RemoteStarted,
    Admitted,
}

/// Monotonic checkpoints of one attempt, used to prove ordering and report
/// latencies in development traces.
#[derive(Clone, Debug)]
pub struct JoinTimeline {
    marks: Vec<(Milestone, Instant)>,
}

impl JoinTimeline {
    pub fn new(clicked_at: Instant) -> Self {
        Self {
            marks: vec![(Milestone::ButtonClicked, clicked_at)],
        }
    }

    pub fn mark(&mut self, milestone: Milestone) -> Duration {
        let now = Instant::now();
        if !self
            .marks
            .iter()
            .any(|(existing, _)| *existing == milestone)
        {
            self.marks.push((milestone, now));
        }
        self.since_click(now)
    }

    fn since_click(&self, at: Instant) -> Duration {
        at.saturating_duration_since(self.marks[0].1)
    }

    pub fn at(&self, milestone: Milestone) -> Option<Instant> {
        self.marks
            .iter()
            .find(|(existing, _)| *existing == milestone)
            .map(|(_, at)| *at)
    }

    /// `click < connecting entered < first frame presented < remote started`.
    pub fn remote_work_followed_first_frame(&self) -> bool {
        let (Some(click), Some(entered), Some(frame), Some(remote)) = (
            self.at(Milestone::ButtonClicked),
            self.at(Milestone::ConnectingEntered),
            self.at(Milestone::ConnectingFirstFramePresented),
            self.at(Milestone::RemoteStarted),
        ) else {
            return false;
        };
        click <= entered && entered <= frame && frame <= remote
    }
}

#[derive(Clone, Debug)]
pub struct JoinSession {
    pub attempt: JoinAttemptId,
    config: Arc<JoinConfiguration>,
    lifecycle: MeetingLifecycle,
    phase: ConnectionPhase,
    created: Option<CreatedMeeting>,
    frame_presented: bool,
    backend_request_id: Option<String>,
    timeline: JoinTimeline,
}

impl JoinSession {
    pub fn lifecycle(&self) -> MeetingLifecycle {
        self.lifecycle
    }

    pub fn phase(&self) -> ConnectionPhase {
        self.phase
    }

    pub fn config(&self) -> &Arc<JoinConfiguration> {
        &self.config
    }

    pub fn created(&self) -> Option<&CreatedMeeting> {
        self.created.as_ref()
    }

    pub fn timeline(&self) -> &JoinTimeline {
        &self.timeline
    }

    pub fn timeline_mut(&mut self) -> &mut JoinTimeline {
        &mut self.timeline
    }

    pub fn backend_request_id(&self) -> Option<&str> {
        self.backend_request_id.as_deref()
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.lifecycle,
            MeetingLifecycle::Connecting
                | MeetingLifecycle::WaitingInLobby
                | MeetingLifecycle::InMeeting
                | MeetingLifecycle::Reconnecting
                | MeetingLifecycle::Leaving
        )
    }
}

fn transition_allowed(from: MeetingLifecycle, to: MeetingLifecycle) -> bool {
    use MeetingLifecycle::*;
    matches!(
        (from, to),
        (PreJoin, Connecting)
            | (Connecting, WaitingInLobby)
            | (Connecting, InMeeting)
            | (Connecting, Failed)
            | (Connecting, Leaving)
            | (WaitingInLobby, InMeeting)
            | (WaitingInLobby, Failed)
            | (WaitingInLobby, Leaving)
            | (InMeeting, Reconnecting)
            | (InMeeting, Leaving)
            | (InMeeting, Closed)
            | (Reconnecting, InMeeting)
            | (Reconnecting, Leaving)
            | (Reconnecting, Closed)
            | (Failed, Connecting)
            | (Failed, PreJoin)
            | (Failed, Closed)
            | (Leaving, Closed)
    )
}

/// Single-flight controller for join attempts.
#[derive(Default)]
pub struct JoinController {
    active: Option<JoinSession>,
}

impl JoinController {
    pub fn active(&self) -> Option<&JoinSession> {
        self.active.as_ref()
    }

    pub fn active_mut(&mut self) -> Option<&mut JoinSession> {
        self.active.as_mut()
    }

    fn session_mut(&mut self, attempt: JoinAttemptId) -> Option<&mut JoinSession> {
        self.active
            .as_mut()
            .filter(|session| session.attempt == attempt)
    }

    pub fn is_current(&self, attempt: JoinAttemptId) -> bool {
        self.active
            .as_ref()
            .is_some_and(|session| session.attempt == attempt && session.is_busy())
    }

    pub fn lifecycle(&self) -> MeetingLifecycle {
        self.active
            .as_ref()
            .map_or(MeetingLifecycle::PreJoin, |session| session.lifecycle)
    }

    /// Starts an attempt in `Connecting` / `NotStarted`. No remote work is
    /// released here.
    pub fn begin(
        &mut self,
        attempt: JoinAttemptId,
        clicked_at: Instant,
        config: JoinConfiguration,
    ) -> Result<(), JoinRejected> {
        if self.active.as_ref().is_some_and(JoinSession::is_busy) {
            return Err(JoinRejected::AlreadyInFlight);
        }
        let mut timeline = JoinTimeline::new(clicked_at);
        timeline.mark(Milestone::ConfigurationCaptured);
        timeline.mark(Milestone::ConnectingEntered);
        self.active = Some(JoinSession {
            attempt,
            config: Arc::new(config),
            lifecycle: MeetingLifecycle::Connecting,
            phase: ConnectionPhase::NotStarted,
            created: None,
            frame_presented: false,
            backend_request_id: None,
            timeline,
        });
        Ok(())
    }

    /// Called when the Connecting frame has been presented (or when the
    /// frame-delivery watchdog gives up). Releases the first remote step once.
    pub fn frame_presented(&mut self, attempt: JoinAttemptId) -> Option<JoinStep> {
        let session = self.session_mut(attempt)?;
        if session.lifecycle != MeetingLifecycle::Connecting || session.frame_presented {
            return None;
        }
        session.frame_presented = true;
        session
            .timeline
            .mark(Milestone::ConnectingFirstFramePresented);
        let step = match (&session.created, session.config.target) {
            (Some(created), _) => {
                session.phase = ConnectionPhase::JoiningMeeting;
                JoinStep::JoinMeeting {
                    join_url: created.join_url.clone(),
                    meeting_data_json: created.meeting_data_json.clone(),
                }
            }
            (None, JoinTarget::CreateInstant) => {
                session.phase = ConnectionPhase::CreatingMeeting;
                JoinStep::CreateMeeting {
                    title: session.config.meeting_title.clone(),
                }
            }
            (None, JoinTarget::Existing) => {
                session.phase = ConnectionPhase::JoiningMeeting;
                JoinStep::JoinMeeting {
                    join_url: session.config.join_url.clone(),
                    meeting_data_json: session.config.meeting_data_json.clone(),
                }
            }
        };
        session.timeline.mark(Milestone::RemoteStarted);
        Some(step)
    }

    pub fn meeting_created(
        &mut self,
        attempt: JoinAttemptId,
        created: CreatedMeeting,
    ) -> Option<JoinStep> {
        let session = self.session_mut(attempt)?;
        if session.lifecycle != MeetingLifecycle::Connecting
            || session.phase != ConnectionPhase::CreatingMeeting
        {
            return None;
        }
        session.phase = ConnectionPhase::JoiningMeeting;
        let step = JoinStep::JoinMeeting {
            join_url: created.join_url.clone(),
            meeting_data_json: created.meeting_data_json.clone(),
        };
        session.created = Some(created);
        Some(step)
    }

    /// Records the backend request id of the call. Late observations carrying
    /// another id are ignored by [`Self::observe_call`].
    pub fn join_dispatched(&mut self, attempt: JoinAttemptId, request_id: String) -> bool {
        let Some(session) = self.session_mut(attempt) else {
            return false;
        };
        if session.lifecycle != MeetingLifecycle::Connecting
            || session.phase != ConnectionPhase::JoiningMeeting
        {
            return false;
        }
        session.backend_request_id = Some(request_id);
        session.phase = ConnectionPhase::InitializingSignaling;
        true
    }

    pub fn fail(&mut self, attempt: JoinAttemptId) -> bool {
        let Some(session) = self.session_mut(attempt) else {
            return false;
        };
        if session.lifecycle == MeetingLifecycle::Failed {
            return true;
        }
        if !transition_allowed(session.lifecycle, MeetingLifecycle::Failed) {
            return false;
        }
        session.lifecycle = MeetingLifecycle::Failed;
        session.phase = ConnectionPhase::Failed;
        session.backend_request_id = None;
        true
    }

    /// Applies a call-state observation for `request_id`.
    pub fn observe_call(
        &mut self,
        request_id: &str,
        observation: CallObservation,
    ) -> Option<(JoinAttemptId, JoinOutcome)> {
        let session = self.active.as_mut()?;
        if session.backend_request_id.as_deref() != Some(request_id) {
            return None;
        }
        let attempt = session.attempt;
        use CallStateKind as C;
        use MeetingLifecycle as L;
        let outcome = match (session.lifecycle, observation.state) {
            (L::Connecting | L::WaitingInLobby, C::Starting) => {
                session.phase = ConnectionPhase::InitializingSignaling;
                None
            }
            (L::Connecting | L::WaitingInLobby, C::Connecting) => {
                session.phase = ConnectionPhase::NegotiatingMedia;
                if observation.in_lobby && session.lifecycle == L::Connecting {
                    session.lifecycle = L::WaitingInLobby;
                    Some(JoinOutcome::LobbyEntered)
                } else {
                    None
                }
            }
            (L::Connecting | L::WaitingInLobby, C::Connected) if !observation.in_lobby => {
                session.lifecycle = L::InMeeting;
                session.phase = ConnectionPhase::Connected;
                session.timeline.mark(Milestone::Admitted);
                Some(JoinOutcome::EnterMeeting)
            }
            (L::Connecting, C::Connected) => {
                // Transport is up but the service still holds the participant
                // in the lobby: wait for admission.
                session.lifecycle = L::WaitingInLobby;
                Some(JoinOutcome::LobbyEntered)
            }
            (L::Connecting | L::WaitingInLobby, C::Failed | C::Ended | C::Idle) => {
                session.lifecycle = L::Failed;
                session.phase = ConnectionPhase::Failed;
                Some(JoinOutcome::Failed)
            }
            (L::InMeeting, C::Reconnecting) => {
                session.lifecycle = L::Reconnecting;
                Some(JoinOutcome::Reconnecting)
            }
            (L::Reconnecting, C::Connected) => {
                session.lifecycle = L::InMeeting;
                Some(JoinOutcome::Reconnected)
            }
            (L::InMeeting | L::Reconnecting, C::Failed | C::Ended | C::Idle) => {
                session.lifecycle = L::Closed;
                Some(JoinOutcome::MeetingEnded)
            }
            _ => None,
        };
        outcome.map(|outcome| (attempt, outcome))
    }

    /// User closed the window or pressed Cancel. Returns the cancelled attempt.
    pub fn cancel(&mut self) -> Option<JoinAttemptId> {
        let session = self.active.as_mut()?;
        if !session.is_busy() && session.lifecycle != MeetingLifecycle::Failed {
            self.active = None;
            return None;
        }
        let attempt = session.attempt;
        // Leaving then Closed; a cancelled attempt is dropped entirely so late
        // answers cannot match it.
        self.active = None;
        Some(attempt)
    }

    /// Retry after `Failed`. Keeps the configuration and, when the room was
    /// already created, reuses it. The new attempt must present the Connecting
    /// frame again before remote work restarts.
    pub fn retry(&mut self, attempt: JoinAttemptId, clicked_at: Instant) -> bool {
        let Some(previous) = self.active.take() else {
            return false;
        };
        if previous.lifecycle != MeetingLifecycle::Failed {
            self.active = Some(previous);
            return false;
        }
        let mut timeline = JoinTimeline::new(clicked_at);
        timeline.mark(Milestone::ConfigurationCaptured);
        timeline.mark(Milestone::ConnectingEntered);
        self.active = Some(JoinSession {
            attempt,
            config: previous.config,
            lifecycle: MeetingLifecycle::Connecting,
            phase: ConnectionPhase::NotStarted,
            created: previous.created,
            frame_presented: false,
            backend_request_id: None,
            timeline,
        });
        true
    }

    /// Back to the pre-join screen from `Failed`.
    pub fn back_to_prejoin(&mut self) -> Option<JoinSession> {
        if self
            .active
            .as_ref()
            .is_some_and(|session| session.lifecycle == MeetingLifecycle::Failed)
        {
            return self.active.take();
        }
        None
    }

    /// The meeting ended normally.
    pub fn finish(&mut self) {
        self.active = None;
    }
}

/// Development-only trace: `SUPERIOR_MEETING_TRACE=1` in a debug build.
/// Fields must stay content-free: no URLs, titles, tokens or names.
#[inline]
pub fn trace(event: &'static str, attempt: JoinAttemptId, fields: &str) {
    #[cfg(debug_assertions)]
    crate::startup_trace::meeting_event(event, attempt, "meeting-join", fields);
    #[cfg(not(debug_assertions))]
    let _ = (event, attempt, fields);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(target: JoinTarget) -> JoinConfiguration {
        JoinConfiguration {
            target,
            meeting_title: "Reunião".into(),
            join_url: "https://teams.example/meet/1".into(),
            meeting_data_json: "{}".into(),
            camera_enabled: true,
            camera_device_id: Some("cam".into()),
            microphone_enabled: false,
            microphone_device_id: None,
            speaker_device_id: None,
            audio_mode: JoinAudioMode::Computer,
            transfer_other_devices: false,
            background_choice: "blur".into(),
            invite_on_join: false,
            account_display_name: "Usuário".into(),
        }
    }

    fn begun(target: JoinTarget) -> (JoinController, JoinAttemptId) {
        let mut controller = JoinController::default();
        let attempt = next_attempt_id();
        controller
            .begin(attempt, Instant::now(), config(target))
            .unwrap();
        (controller, attempt)
    }

    #[test]
    fn connecting_is_entered_before_any_remote_step() {
        let (controller, _) = begun(JoinTarget::CreateInstant);
        let session = controller.active().unwrap();
        assert_eq!(session.lifecycle(), MeetingLifecycle::Connecting);
        assert_eq!(session.phase(), ConnectionPhase::NotStarted);
    }

    #[test]
    fn remote_step_is_released_only_by_first_frame_and_only_once() {
        let (mut controller, attempt) = begun(JoinTarget::CreateInstant);
        assert!(matches!(
            controller.frame_presented(attempt),
            Some(JoinStep::CreateMeeting { .. })
        ));
        assert_eq!(
            controller.active().unwrap().phase(),
            ConnectionPhase::CreatingMeeting
        );
        assert!(controller.frame_presented(attempt).is_none());
        assert!(
            controller
                .active()
                .unwrap()
                .timeline()
                .remote_work_followed_first_frame()
        );
    }

    #[test]
    fn delayed_frame_delivery_keeps_remote_work_unstarted() {
        let (mut controller, attempt) = begun(JoinTarget::CreateInstant);
        std::thread::sleep(Duration::from_millis(20));
        let session = controller.active().unwrap();
        assert_eq!(session.phase(), ConnectionPhase::NotStarted);
        assert!(
            session
                .timeline()
                .at(Milestone::ConnectingFirstFramePresented)
                .is_none()
        );
        assert!(matches!(
            controller.frame_presented(attempt),
            Some(JoinStep::CreateMeeting { .. })
        ));
    }

    #[test]
    fn existing_meeting_never_creates_a_room() {
        let (mut controller, attempt) = begun(JoinTarget::Existing);
        assert!(matches!(
            controller.frame_presented(attempt),
            Some(JoinStep::JoinMeeting { .. })
        ));
        assert_eq!(
            controller.active().unwrap().phase(),
            ConnectionPhase::JoiningMeeting
        );
    }

    #[test]
    fn second_click_is_rejected_while_in_flight() {
        let (mut controller, _) = begun(JoinTarget::CreateInstant);
        let second = controller.begin(
            next_attempt_id(),
            Instant::now(),
            config(JoinTarget::CreateInstant),
        );
        assert_eq!(second, Err(JoinRejected::AlreadyInFlight));
    }

    #[test]
    fn stale_attempt_cannot_start_remote_work() {
        let (mut controller, attempt) = begun(JoinTarget::CreateInstant);
        assert_eq!(controller.cancel(), Some(attempt));
        assert!(controller.frame_presented(attempt).is_none());
        assert!(
            controller
                .meeting_created(
                    attempt,
                    CreatedMeeting {
                        join_url: "u".into(),
                        meeting_data_json: "{}".into(),
                        title: "t".into()
                    }
                )
                .is_none()
        );
        assert_eq!(controller.lifecycle(), MeetingLifecycle::PreJoin);
    }

    #[test]
    fn created_meeting_leads_to_join_and_lobby_then_admission() {
        let (mut controller, attempt) = begun(JoinTarget::CreateInstant);
        controller.frame_presented(attempt).unwrap();
        let step = controller
            .meeting_created(
                attempt,
                CreatedMeeting {
                    join_url: "https://teams.example/new".into(),
                    meeting_data_json: "{\"a\":1}".into(),
                    title: "Nova".into(),
                },
            )
            .unwrap();
        assert!(matches!(step, JoinStep::JoinMeeting { .. }));
        assert!(controller.join_dispatched(attempt, "req-1".into()));

        let lobby = controller.observe_call(
            "req-1",
            CallObservation {
                state: CallStateKind::Connecting,
                in_lobby: true,
            },
        );
        assert_eq!(lobby, Some((attempt, JoinOutcome::LobbyEntered)));
        assert_eq!(controller.lifecycle(), MeetingLifecycle::WaitingInLobby);

        let admitted = controller.observe_call(
            "req-1",
            CallObservation {
                state: CallStateKind::Connected,
                in_lobby: false,
            },
        );
        assert_eq!(admitted, Some((attempt, JoinOutcome::EnterMeeting)));
        assert_eq!(controller.lifecycle(), MeetingLifecycle::InMeeting);
    }

    #[test]
    fn connected_while_service_reports_lobby_does_not_enter_meeting() {
        let (mut controller, attempt) = begun(JoinTarget::Existing);
        controller.frame_presented(attempt).unwrap();
        controller.join_dispatched(attempt, "req".into());
        let outcome = controller.observe_call(
            "req",
            CallObservation {
                state: CallStateKind::Connected,
                in_lobby: true,
            },
        );
        assert_eq!(outcome, Some((attempt, JoinOutcome::LobbyEntered)));
        assert_ne!(controller.lifecycle(), MeetingLifecycle::InMeeting);
    }

    #[test]
    fn observations_for_other_requests_are_ignored() {
        let (mut controller, attempt) = begun(JoinTarget::Existing);
        controller.frame_presented(attempt).unwrap();
        controller.join_dispatched(attempt, "req-new".into());
        assert!(
            controller
                .observe_call(
                    "req-old",
                    CallObservation {
                        state: CallStateKind::Connected,
                        in_lobby: false,
                    },
                )
                .is_none()
        );
        assert_eq!(controller.lifecycle(), MeetingLifecycle::Connecting);
    }

    #[test]
    fn failure_then_retry_reuses_created_room_and_waits_for_a_new_frame() {
        let (mut controller, attempt) = begun(JoinTarget::CreateInstant);
        controller.frame_presented(attempt).unwrap();
        controller
            .meeting_created(
                attempt,
                CreatedMeeting {
                    join_url: "https://teams.example/new".into(),
                    meeting_data_json: "{}".into(),
                    title: "Nova".into(),
                },
            )
            .unwrap();
        controller.join_dispatched(attempt, "req".into());
        let failed = controller.observe_call(
            "req",
            CallObservation {
                state: CallStateKind::Failed,
                in_lobby: false,
            },
        );
        assert_eq!(failed, Some((attempt, JoinOutcome::Failed)));
        assert_eq!(controller.lifecycle(), MeetingLifecycle::Failed);

        let retry = next_attempt_id();
        assert!(controller.retry(retry, Instant::now()));
        assert_eq!(controller.lifecycle(), MeetingLifecycle::Connecting);
        assert_eq!(
            controller.active().unwrap().phase(),
            ConnectionPhase::NotStarted
        );
        // Remote work restarts only after the new frame, and joins the room
        // created earlier instead of creating another one.
        assert!(matches!(
            controller.frame_presented(retry),
            Some(JoinStep::JoinMeeting { join_url, .. }) if join_url == "https://teams.example/new"
        ));
    }

    #[test]
    fn invalid_transitions_are_rejected() {
        assert!(!transition_allowed(
            MeetingLifecycle::PreJoin,
            MeetingLifecycle::InMeeting
        ));
        assert!(!transition_allowed(
            MeetingLifecycle::Connecting,
            MeetingLifecycle::Reconnecting
        ));
        assert!(!transition_allowed(
            MeetingLifecycle::Closed,
            MeetingLifecycle::Connecting
        ));
    }

    #[test]
    fn placeholder_devices_are_not_forwarded() {
        assert_eq!(normalize_device_id(Some("default-camera".into())), None);
        assert_eq!(normalize_device_id(Some(String::new())), None);
        assert_eq!(
            normalize_device_id(Some("0x1234".into())),
            Some("0x1234".into())
        );
    }
}
