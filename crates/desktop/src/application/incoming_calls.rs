//! Bounded, session-owned incoming invitation controller. This is the single
//! authority for local answer/decline claims and duplicate suppression.
use crate::{
    domain::incoming_call::{IncomingCallPhase, IncomingCallSnapshot},
    errors::AppError,
    infrastructure::remote::teams::incoming_call::IncomingMediaSession,
};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

pub(crate) enum IncomingCommand {
    Accept(oneshot::Sender<Result<IncomingMediaSession, AppError>>),
    Decline,
}
struct PendingInvitation {
    snapshot: IncomingCallSnapshot,
    commands: mpsc::Sender<IncomingCommand>,
}
#[derive(Default)]
pub(crate) struct IncomingCallRegistry {
    pending: VecDeque<PendingInvitation>,
    generation: Option<u64>,
    seen: HashMap<String, Instant>,
}
impl IncomingCallRegistry {
    pub fn register(
        &mut self,
        snapshot: IncomingCallSnapshot,
        commands: mpsc::Sender<IncomingCommand>,
        now: Instant,
    ) -> bool {
        if self.generation != Some(snapshot.generation) {
            self.clear();
            self.generation = Some(snapshot.generation);
        }
        self.seen
            .retain(|_, seen| now.saturating_duration_since(*seen) < Duration::from_secs(120));
        if self.pending.len() >= 4 || self.seen.contains_key(&snapshot.call_id) {
            return false;
        }
        if self.seen.len() >= 256 {
            if let Some(oldest) = self
                .seen
                .iter()
                .min_by_key(|(_, at)| *at)
                .map(|(id, _)| id.clone())
            {
                self.seen.remove(&oldest);
            }
        }
        self.seen.insert(snapshot.call_id.clone(), now);
        self.pending
            .push_back(PendingInvitation { snapshot, commands });
        true
    }
    pub fn snapshot(&self) -> Option<IncomingCallSnapshot> {
        self.pending.front().map(|entry| entry.snapshot.clone())
    }
    pub fn claim(
        &mut self,
        id: &str,
        phase: IncomingCallPhase,
    ) -> Result<mpsc::Sender<IncomingCommand>, AppError> {
        let Some(entry) = self
            .pending
            .iter_mut()
            .find(|entry| entry.snapshot.call_id == id)
        else {
            return Err(AppError::new(
                "incoming_ended",
                "A chamada já foi encerrada.",
            ));
        };
        if entry.snapshot.phase != IncomingCallPhase::Ringing {
            return Err(AppError::new(
                "incoming_action_pending",
                "A chamada já está sendo atendida ou recusada.",
            ));
        }
        entry.snapshot.phase = phase;
        Ok(entry.commands.clone())
    }
    pub fn finish(&mut self, id: &str) {
        self.pending.retain(|entry| entry.snapshot.call_id != id);
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.seen.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot(id: &str) -> IncomingCallSnapshot {
        IncomingCallSnapshot {
            call_id: id.into(),
            ..Default::default()
        }
    }
    #[test]
    fn incoming_claim_is_atomic_and_cancel_wins() {
        let mut registry = IncomingCallRegistry::default();
        let (tx, _rx) = mpsc::channel(1);
        assert!(registry.register(snapshot("one"), tx.clone(), Instant::now()));
        assert!(!registry.register(snapshot("one"), tx, Instant::now()));
        assert!(registry.claim("one", IncomingCallPhase::Accepting).is_ok());
        assert!(registry.claim("one", IncomingCallPhase::Declining).is_err());
        registry.finish("one");
        assert!(registry.claim("one", IncomingCallPhase::Accepting).is_err());
    }
    #[test]
    fn incoming_queue_is_bounded_and_logout_drops_commands() {
        let mut registry = IncomingCallRegistry::default();
        let (tx, mut rx) = mpsc::channel(1);
        assert!(registry.register(snapshot("one"), tx, Instant::now()));
        for index in 2..=4 {
            let (tx, _) = mpsc::channel(1);
            assert!(registry.register(snapshot(&index.to_string()), tx, Instant::now()));
        }
        let (tx, _) = mpsc::channel(1);
        assert!(!registry.register(snapshot("five"), tx, Instant::now()));
        registry.clear();
        assert!(rx.try_recv().is_err());
        assert!(registry.snapshot().is_none());
    }
}
