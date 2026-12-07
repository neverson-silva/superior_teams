use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Created,
    Starting,
    Running,
    Paused,
    Stopping,
    Stopped,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidSessionTransition {
    pub from: SessionState,
    pub to: SessionState,
}

impl std::fmt::Display for InvalidSessionTransition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "invalid session transition: {:?} -> {:?}",
            self.from, self.to
        )
    }
}

impl std::error::Error for InvalidSessionTransition {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MediaSession {
    pub id: String,
    pub state: SessionState,
    pub failure: Option<String>,
}

impl MediaSession {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            state: SessionState::Created,
            failure: None,
        }
    }

    pub fn transition(&mut self, next: SessionState) -> Result<(), InvalidSessionTransition> {
        let allowed = matches!(
            (self.state, next),
            (
                SessionState::Created,
                SessionState::Starting | SessionState::Failed
            ) | (
                SessionState::Starting,
                SessionState::Running | SessionState::Stopping | SessionState::Failed
            ) | (
                SessionState::Running,
                SessionState::Paused | SessionState::Stopping | SessionState::Failed
            ) | (
                SessionState::Paused,
                SessionState::Running | SessionState::Stopping | SessionState::Failed
            ) | (
                SessionState::Stopping,
                SessionState::Stopped | SessionState::Failed
            ) | (
                SessionState::Failed,
                SessionState::Stopping | SessionState::Stopped
            )
        );
        if !allowed {
            return Err(InvalidSessionTransition {
                from: self.state,
                to: next,
            });
        }
        self.state = next;
        if next == SessionState::Failed && self.failure.is_none() {
            self.failure = Some("unspecified media session failure".to_owned());
        }
        if next == SessionState::Running {
            self.failure = None;
        }
        Ok(())
    }

    pub fn fail(&mut self, reason: impl Into<String>) -> Result<(), InvalidSessionTransition> {
        self.transition(SessionState::Failed)?;
        self.failure = Some(reason.into());
        Ok(())
    }
}
