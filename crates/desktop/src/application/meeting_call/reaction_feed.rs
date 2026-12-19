//! Bounded reaction feed state shared by meeting controls and updates.
use super::*;

impl MeetingReactionFeed {
    #[cfg(test)]
    pub(super) fn reserve_id(&mut self, id: &str) {
        self.remember_id(id);
    }

    #[cfg(test)]
    pub(super) fn forget_id(&mut self, id: &str) {
        self.seen_ids.retain(|seen| seen != id);
    }

    pub(super) fn remember_id(&mut self, id: &str) {
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return;
        }
        if self.seen_ids.iter().any(|seen| seen == id) {
            return;
        }
        if self.seen_ids.len() >= MAX_SEEN_REACTION_IDS {
            self.seen_ids.pop_front();
        }
        self.seen_ids.push_back(id.to_owned());
    }

    pub(super) fn push(
        &mut self,
        reaction_id: Option<String>,
        participant_id: String,
        kind: MeetingReactionKind,
        skin_tone: Option<u8>,
        count: u32,
        now: StdInstant,
    ) -> bool {
        if let Some(id) = reaction_id.as_deref() {
            if self.seen_ids.iter().any(|seen| seen == id) {
                return false;
            }
            self.remember_id(id);
        }
        self.next_sequence = self.next_sequence.wrapping_add(1).max(1);
        if self.active.len() >= MAX_LIVE_REACTIONS {
            self.active.pop_front();
        }
        self.active.push_back(TimedMeetingReaction {
            value: LiveMeetingReaction {
                sequence: self.next_sequence,
                reaction_id,
                participant_id,
                kind,
                skin_tone: skin_tone.filter(|tone| (1..=5).contains(tone)),
                count: count.clamp(1, 100),
            },
            expires_at: now + LIVE_REACTION_TTL,
        });
        true
    }

    pub(super) fn prune(&mut self, now: StdInstant) -> bool {
        let before = self.active.len();
        self.active.retain(|entry| entry.expires_at > now);
        self.active.len() != before
    }

    pub(super) fn snapshot(&self) -> Vec<LiveMeetingReaction> {
        self.active
            .iter()
            .map(|entry| entry.value.clone())
            .collect()
    }
}
