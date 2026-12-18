//! Centralized, ephemeral, thread-safe real-time typing state manager.
//!
//! Hexagonal First: this module owns the domain rules for typing indicators
//! without depending on GPUI, local persistence, or network transport details.
//!
//! Design guarantees:
//! - Ephemeral only (never persisted to local database).
//! - Indexed by `conversation_id`, individual participants keyed by normalized `participant_id`.
//! - Memory strictly proportional to *active* typers (empty conversation entries are
//!   removed immediately on clear, message arrival, or expiration).
//! - Deterministic participant ordering (FIFO start order, preserved across TTL renewals).
//! - Centralized expiration via [`TypingManager::next_expiration`] +
//!   [`TypingManager::expire_due`] so callers run a single timer/sleep task instead
//!   of spawning per-event or per-conversation timers.
//! - TTL defaults to [`TYPING_TTL`] (8 seconds), matching the original Tauri implementation
//!   (`ChatScreen.tsx:3170`, `8_000` ms) and Microsoft Teams' ~4-5s typing heartbeat cadence.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Standard typing indicator time-to-live matching the original Tauri implementation (8 000 ms).
pub const TYPING_TTL: Duration = Duration::from_secs(8);

/// Defensive upper bound on simultaneously tracked conversations with active typers.
pub const MAX_ACTIVE_CONVERSATIONS: usize = 512;

/// Defensive upper bound on simultaneously tracked typers per conversation.
pub const MAX_PARTICIPANTS_PER_CONVERSATION: usize = 64;

/// Normalized inbound typing event produced by the realtime transport layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypingEvent {
    pub conversation_id: String,
    pub participant_id: String,
    pub display_name: String,
    pub active: bool,
    pub event_timestamp_ms: Option<i64>,
}

/// Immutable snapshot of one participant currently typing in a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypingParticipantSnapshot {
    pub participant_id: String,
    pub display_name: String,
}

/// Centralized snapshot of all currently active typing conversations.
/// Only conversations with at least one active participant are present.
pub type TypingStateSnapshot = HashMap<String, Vec<TypingParticipantSnapshot>>;

/// Result of applying an event to [`TypingManager`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TypingUpdateOutcome {
    /// `true` when the visible typing state changed and reactive subscribers
    /// (ChatList / ChatView) must be notified.
    /// Note: a heartbeat renewal for an already-active participant with the same
    /// display name sets `state_changed = false` to avoid unnecessary UI re-renders.
    pub state_changed: bool,
    /// `true` when the earliest expiration deadline may have changed and the
    /// centralized expiration scheduler should be woken.
    pub schedule_changed: bool,
}

#[derive(Clone, Debug)]
struct TypingEntry {
    participant_id: String,
    display_name: String,
    expires_at: Instant,
    last_event_timestamp_ms: Option<i64>,
    order_seq: u64,
}

/// Normalizes a Teams participant identifier so the same user always maps to
/// the same key regardless of URI prefix or casing.
///
/// Examples:
/// - `"8:orgid:ABCDEF-1234"` -> `"abcdef-1234"`
/// - `"  ABCDEF-1234  "` -> `"abcdef-1234"`
/// - `"8:teamsvisitor:GuestId"` -> `"8:teamsvisitor:guestid"`
pub fn normalize_participant_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lowered = trimmed.to_ascii_lowercase();
    if let Some(stripped) = lowered.strip_prefix("8:orgid:") {
        stripped.trim().to_owned()
    } else {
        lowered
    }
}

/// Centralized manager for active typing indicators across all conversations.
pub struct TypingManager {
    ttl: Duration,
    current_user_id: Option<String>,
    conversations: HashMap<String, HashMap<String, TypingEntry>>,
    /// Tracks recent explicit clear/message timestamps `(conversation_id, participant_id) -> (ts_ms, retain_until)`
    /// to reject delayed out-of-order `Control/Typing` events older than an explicit clear or sent message.
    recent_clear_timestamps: HashMap<(String, String), (i64, Instant)>,
    next_order_seq: u64,
}

impl Default for TypingManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TypingManager {
    /// Creates a manager using the standard [`TYPING_TTL`] (8 seconds).
    pub fn new() -> Self {
        Self::with_ttl(TYPING_TTL)
    }

    /// Creates a manager with a custom TTL (useful for deterministic tests).
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            current_user_id: None,
            conversations: HashMap::new(),
            recent_clear_timestamps: HashMap::new(),
            next_order_seq: 0,
        }
    }

    /// Updates the authenticated user identifier. Any active entry belonging
    /// to this user is purged immediately.
    ///
    /// Returns `true` if any active typing state changed.
    pub fn set_current_user_id(&mut self, user_id: Option<&str>) -> bool {
        let normalized = user_id
            .map(normalize_participant_id)
            .filter(|id| !id.is_empty());
        if self.current_user_id == normalized {
            return false;
        }
        self.current_user_id = normalized.clone();
        let Some(own_id) = normalized else {
            return false;
        };
        let mut changed = false;
        self.conversations.retain(|_, participants| {
            if participants.remove(&own_id).is_some() {
                changed = true;
            }
            !participants.is_empty()
        });
        changed
    }

    /// Returns the normalized current user ID, if configured.
    pub fn current_user_id(&self) -> Option<&str> {
        self.current_user_id.as_deref()
    }

    /// Applies a normalized typing start or explicit stop event at `now`.
    pub fn on_typing(&mut self, event: TypingEvent, now: Instant) -> TypingUpdateOutcome {
        let conversation_id = event.conversation_id.trim();
        let participant_id = normalize_participant_id(&event.participant_id);
        if conversation_id.is_empty() || participant_id.is_empty() {
            return TypingUpdateOutcome::default();
        }
        if self.current_user_id.as_deref() == Some(participant_id.as_str()) {
            return TypingUpdateOutcome::default();
        }

        let display_name = event.display_name.trim().to_owned();
        let event_ts = event.event_timestamp_ms;

        if event.active {
            // Reject delayed out-of-order `Typing` that predates a newer explicit clear or message.
            if let Some(ts) = event_ts {
                let clear_key = (conversation_id.to_owned(), participant_id.clone());
                if let Some(&(cleared_ts, retain_until)) =
                    self.recent_clear_timestamps.get(&clear_key)
                {
                    if now < retain_until && ts < cleared_ts {
                        return TypingUpdateOutcome::default();
                    }
                    if ts >= cleared_ts || now >= retain_until {
                        self.recent_clear_timestamps.remove(&clear_key);
                    }
                }
            }

            if let Some(participants) = self.conversations.get_mut(conversation_id)
                && let Some(existing) = participants.get_mut(&participant_id)
            {
                if let (Some(incoming_ts), Some(prev_ts)) =
                    (event_ts, existing.last_event_timestamp_ms)
                    && incoming_ts < prev_ts
                {
                    return TypingUpdateOutcome::default();
                }
                existing.expires_at = now + self.ttl;
                if let Some(incoming_ts) = event_ts {
                    existing.last_event_timestamp_ms = Some(
                        existing
                            .last_event_timestamp_ms
                            .map_or(incoming_ts, |prev| prev.max(incoming_ts)),
                    );
                }
                let mut state_changed = false;
                if !display_name.is_empty() && existing.display_name != display_name {
                    existing.display_name = display_name;
                    state_changed = true;
                }
                return TypingUpdateOutcome {
                    state_changed,
                    schedule_changed: true,
                };
            }

            // Defensive bound: evict expired entries first, then oldest conversation if still full.
            if !self.conversations.contains_key(conversation_id)
                && self.conversations.len() >= MAX_ACTIVE_CONVERSATIONS
            {
                let _ = self.expire_due(now);
                if self.conversations.len() >= MAX_ACTIVE_CONVERSATIONS {
                    self.evict_earliest_expiring_conversation();
                }
            }

            let order_seq = self.alloc_order_seq();
            let participants = self
                .conversations
                .entry(conversation_id.to_owned())
                .or_default();
            if participants.len() >= MAX_PARTICIPANTS_PER_CONVERSATION
                && !participants.contains_key(&participant_id)
            {
                if let Some(oldest_key) = participants
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires_at)
                    .map(|(key, _)| key.clone())
                {
                    participants.remove(&oldest_key);
                }
            }
            participants.insert(
                participant_id.clone(),
                TypingEntry {
                    participant_id,
                    display_name,
                    expires_at: now + self.ttl,
                    last_event_timestamp_ms: event_ts,
                    order_seq,
                },
            );
            TypingUpdateOutcome {
                state_changed: true,
                schedule_changed: true,
            }
        } else {
            // Explicit clear (`Control/ClearTyping`).
            if let Some(participants) = self.conversations.get_mut(conversation_id) {
                if let Some(existing) = participants.get(&participant_id)
                    && let (Some(incoming_ts), Some(prev_ts)) =
                        (event_ts, existing.last_event_timestamp_ms)
                    && incoming_ts < prev_ts
                {
                    // Stale `ClearTyping` older than a newer `Typing` start -> ignore.
                    return TypingUpdateOutcome::default();
                }
                let removed = participants.remove(&participant_id).is_some();
                if participants.is_empty() {
                    self.conversations.remove(conversation_id);
                }
                if let Some(ts) = event_ts {
                    self.record_clear_timestamp(conversation_id, &participant_id, ts, now);
                }
                TypingUpdateOutcome {
                    state_changed: removed,
                    schedule_changed: removed,
                }
            } else {
                if let Some(ts) = event_ts {
                    self.record_clear_timestamp(conversation_id, &participant_id, ts, now);
                }
                TypingUpdateOutcome::default()
            }
        }
    }

    /// Clears a participant's typing state immediately when a real message from
    /// that participant arrives in `conversation_id`.
    pub fn on_message_received(
        &mut self,
        conversation_id: &str,
        sender_id: &str,
        event_timestamp_ms: Option<i64>,
        now: Instant,
    ) -> TypingUpdateOutcome {
        let conversation_id = conversation_id.trim();
        let participant_id = normalize_participant_id(sender_id);
        if conversation_id.is_empty() || participant_id.is_empty() {
            return TypingUpdateOutcome::default();
        }
        if let Some(ts) = event_timestamp_ms {
            self.record_clear_timestamp(conversation_id, &participant_id, ts, now);
        }
        let Some(participants) = self.conversations.get_mut(conversation_id) else {
            return TypingUpdateOutcome::default();
        };
        if let Some(existing) = participants.get(&participant_id)
            && let (Some(msg_ts), Some(typing_ts)) =
                (event_timestamp_ms, existing.last_event_timestamp_ms)
            && msg_ts < typing_ts
        {
            return TypingUpdateOutcome::default();
        }
        let removed = participants.remove(&participant_id).is_some();
        if participants.is_empty() {
            self.conversations.remove(conversation_id);
        }
        TypingUpdateOutcome {
            state_changed: removed,
            schedule_changed: removed,
        }
    }

    /// Expires all participants whose deadline is at or before `now` and prunes
    /// empty conversation maps and stale clear timestamps.
    ///
    /// Returns `true` if any active typing participant was expired.
    pub fn expire_due(&mut self, now: Instant) -> bool {
        let mut changed = false;
        self.conversations.retain(|_, participants| {
            let before = participants.len();
            participants.retain(|_, entry| entry.expires_at > now);
            if participants.len() != before {
                changed = true;
            }
            !participants.is_empty()
        });
        self.recent_clear_timestamps
            .retain(|_, (_, retain_until)| *retain_until > now);
        changed
    }

    /// Returns the earliest expiration instant across all active typing entries,
    /// or `None` when nobody is currently typing.
    pub fn next_expiration(&self) -> Option<Instant> {
        self.conversations
            .values()
            .flat_map(|participants| participants.values())
            .map(|entry| entry.expires_at)
            .min()
    }

    /// Clears all active typing state (e.g. on transport disconnect, logout, or account switch).
    ///
    /// Returns `true` if any active typing state was cleared.
    pub fn clear_all(&mut self) -> bool {
        let had_active = !self.conversations.is_empty();
        self.conversations.clear();
        self.recent_clear_timestamps.clear();
        had_active
    }

    /// Returns an ordered snapshot of active typers for a single conversation.
    pub fn participants_for(&self, conversation_id: &str) -> Vec<TypingParticipantSnapshot> {
        let Some(participants) = self.conversations.get(conversation_id) else {
            return Vec::new();
        };
        Self::sorted_participants(participants)
    }

    /// Builds a full snapshot of all currently active typing conversations.
    /// Only conversations with at least one active typer are included.
    pub fn snapshot(&self) -> TypingStateSnapshot {
        self.conversations
            .iter()
            .filter(|(_, participants)| !participants.is_empty())
            .map(|(chat_id, participants)| {
                (chat_id.clone(), Self::sorted_participants(participants))
            })
            .collect()
    }

    /// Number of conversations with at least one active typing participant.
    pub fn active_conversation_count(&self) -> usize {
        self.conversations.len()
    }

    /// Total number of active typing participants across all conversations.
    pub fn active_participant_count(&self) -> usize {
        self.conversations.values().map(HashMap::len).sum()
    }

    /// Number of retained clear-timestamp guard entries (for memory-bound tests).
    pub fn clear_guard_count(&self) -> usize {
        self.recent_clear_timestamps.len()
    }

    fn sorted_participants(
        participants: &HashMap<String, TypingEntry>,
    ) -> Vec<TypingParticipantSnapshot> {
        let mut entries = participants.values().collect::<Vec<_>>();
        entries.sort_by(|left, right| {
            left.order_seq
                .cmp(&right.order_seq)
                .then_with(|| left.participant_id.cmp(&right.participant_id))
        });
        entries
            .into_iter()
            .map(|entry| TypingParticipantSnapshot {
                participant_id: entry.participant_id.clone(),
                display_name: entry.display_name.clone(),
            })
            .collect()
    }

    fn alloc_order_seq(&mut self) -> u64 {
        self.next_order_seq = self.next_order_seq.wrapping_add(1);
        self.next_order_seq
    }

    fn record_clear_timestamp(
        &mut self,
        conversation_id: &str,
        participant_id: &str,
        ts: i64,
        now: Instant,
    ) {
        let retain_until = now + self.ttl.saturating_mul(2);
        if self.recent_clear_timestamps.len() >= MAX_ACTIVE_CONVERSATIONS * 2 {
            self.recent_clear_timestamps
                .retain(|_, (_, exp)| *exp > now);
        }
        let key = (conversation_id.to_owned(), participant_id.to_owned());
        self.recent_clear_timestamps
            .entry(key)
            .and_modify(|(existing_ts, existing_retain)| {
                if ts > *existing_ts {
                    *existing_ts = ts;
                }
                if retain_until > *existing_retain {
                    *existing_retain = retain_until;
                }
            })
            .or_insert((ts, retain_until));
    }

    fn evict_earliest_expiring_conversation(&mut self) {
        let victim = self
            .conversations
            .iter()
            .filter_map(|(chat_id, participants)| {
                participants
                    .values()
                    .map(|entry| entry.expires_at)
                    .max()
                    .map(|latest_expiry| (chat_id.clone(), latest_expiry))
            })
            .min_by_key(|(_, latest_expiry)| *latest_expiry)
            .map(|(chat_id, _)| chat_id);
        if let Some(chat_id) = victim {
            self.conversations.remove(&chat_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evt(chat: &str, user: &str, name: &str, active: bool, ts: Option<i64>) -> TypingEvent {
        TypingEvent {
            conversation_id: chat.into(),
            participant_id: user.into(),
            display_name: name.into(),
            active,
            event_timestamp_ms: ts,
        }
    }

    #[test]
    fn direct_non_selected_single_person_and_clear() {
        let mut mgr = TypingManager::new();
        mgr.set_current_user_id(Some("8:orgid:self-0000"));
        let t0 = Instant::now();

        let out = mgr.on_typing(
            evt("19:direct-a", "8:orgid:User-A", "Ana", true, Some(100)),
            t0,
        );
        assert!(out.state_changed);
        assert!(out.schedule_changed);
        let list = mgr.participants_for("19:direct-a");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].participant_id, "user-a");
        assert_eq!(list[0].display_name, "Ana");

        let cleared = mgr.on_typing(
            evt("19:direct-a", "user-a", "Ana", false, Some(200)),
            t0 + Duration::from_secs(1),
        );
        assert!(cleared.state_changed);
        assert!(mgr.participants_for("19:direct-a").is_empty());
        assert_eq!(mgr.active_conversation_count(), 0);
    }

    #[test]
    fn group_transitions_one_two_three_and_back_to_zero() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        mgr.on_typing(evt("19:grp", "u1", "Ana", true, Some(1)), t0);
        mgr.on_typing(
            evt("19:grp", "u2", "Bruno", true, Some(2)),
            t0 + Duration::from_millis(10),
        );
        mgr.on_typing(
            evt("19:grp", "u3", "Carla", true, Some(3)),
            t0 + Duration::from_millis(20),
        );

        // Deterministic FIFO order: Ana, Bruno, Carla.
        let names = |m: &TypingManager| -> Vec<String> {
            m.participants_for("19:grp")
                .into_iter()
                .map(|p| p.display_name)
                .collect()
        };
        assert_eq!(names(&mgr), vec!["Ana", "Bruno", "Carla"]);

        // 3 -> 2
        mgr.on_typing(
            evt("19:grp", "u2", "Bruno", false, Some(4)),
            t0 + Duration::from_millis(30),
        );
        assert_eq!(names(&mgr), vec!["Ana", "Carla"]);

        // 2 -> 1
        mgr.on_typing(
            evt("19:grp", "u1", "Ana", false, Some(5)),
            t0 + Duration::from_millis(40),
        );
        assert_eq!(names(&mgr), vec!["Carla"]);

        // 1 -> 0
        mgr.on_typing(
            evt("19:grp", "u3", "Carla", false, Some(6)),
            t0 + Duration::from_millis(50),
        );
        assert!(names(&mgr).is_empty());
        assert_eq!(mgr.active_conversation_count(), 0);
    }

    #[test]
    fn simultaneous_multiple_conversations_are_isolated() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        mgr.on_typing(evt("19:chat-1", "u1", "Ana", true, None), t0);
        mgr.on_typing(evt("19:chat-2", "u2", "Bruno", true, None), t0);
        mgr.on_typing(evt("19:chat-2", "u3", "Carla", true, None), t0);
        mgr.on_typing(evt("19:chat-3", "u4", "Diego", true, None), t0);

        let snap = mgr.snapshot();
        assert_eq!(snap.len(), 3);
        assert_eq!(snap["19:chat-1"].len(), 1);
        assert_eq!(snap["19:chat-2"].len(), 2);
        assert_eq!(snap["19:chat-3"].len(), 1);
    }

    #[test]
    fn duplicate_events_deduplicate_by_normalized_id_and_suppress_redundant_renders() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        let first = mgr.on_typing(evt("19:grp", "8:orgid:AAA-111", "Ana", true, Some(10)), t0);
        assert!(first.state_changed);

        // Same user with different case / without prefix -> deduplicated, no redundant UI render!
        let dup = mgr.on_typing(
            evt("19:grp", "aaa-111", "Ana", true, Some(20)),
            t0 + Duration::from_secs(3),
        );
        assert!(!dup.state_changed);
        assert!(dup.schedule_changed);
        assert_eq!(mgr.participants_for("19:grp").len(), 1);

        // If first event had empty name and renewal brings real name, UI MUST update!
        let mut mgr2 = TypingManager::new();
        let a = mgr2.on_typing(evt("19:grp", "aaa-111", "", true, Some(10)), t0);
        assert!(a.state_changed);
        let b = mgr2.on_typing(
            evt("19:grp", "aaa-111", "Ana", true, Some(20)),
            t0 + Duration::from_secs(1),
        );
        assert!(b.state_changed);
        assert_eq!(mgr2.participants_for("19:grp")[0].display_name, "Ana");
    }

    #[test]
    fn own_user_events_are_never_counted() {
        let mut mgr = TypingManager::new();
        mgr.set_current_user_id(Some("8:orgid:SELF-UUID-1234"));
        let t0 = Instant::now();

        let out1 = mgr.on_typing(evt("19:grp", "self-uuid-1234", "Eu Mesmo", true, None), t0);
        let out2 = mgr.on_typing(
            evt("19:grp", "8:orgid:SELF-UUID-1234", "Eu Mesmo", true, None),
            t0,
        );
        assert!(!out1.state_changed);
        assert!(!out2.state_changed);
        assert_eq!(mgr.active_conversation_count(), 0);
    }

    #[test]
    fn ttl_expiration_and_renewal_work_precisely() {
        let mut mgr = TypingManager::with_ttl(Duration::from_secs(8));
        let t0 = Instant::now();

        mgr.on_typing(evt("19:direct", "u1", "Ana", true, None), t0);
        assert_eq!(mgr.next_expiration(), Some(t0 + Duration::from_secs(8)));

        // Not expired at t0 + 7s
        assert!(!mgr.expire_due(t0 + Duration::from_secs(7)));
        assert_eq!(mgr.active_participant_count(), 1);

        // Renew at t0 + 5s -> expires at t0 + 13s
        mgr.on_typing(
            evt("19:direct", "u1", "Ana", true, None),
            t0 + Duration::from_secs(5),
        );
        assert_eq!(mgr.next_expiration(), Some(t0 + Duration::from_secs(13)));

        // Still active at t0 + 10s (original 8s passed)
        assert!(!mgr.expire_due(t0 + Duration::from_secs(10)));
        assert_eq!(mgr.active_participant_count(), 1);

        // Expires at t0 + 13s
        assert!(mgr.expire_due(t0 + Duration::from_secs(13)));
        assert_eq!(mgr.active_participant_count(), 0);
        assert_eq!(mgr.active_conversation_count(), 0);
        assert_eq!(mgr.next_expiration(), None);
    }

    #[test]
    fn out_of_order_events_are_rejected() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        // Explicit clear at ts=200 arrives before delayed start at ts=150
        mgr.on_typing(evt("19:grp", "u1", "Ana", false, Some(200)), t0);
        let stale_start = mgr.on_typing(evt("19:grp", "u1", "Ana", true, Some(150)), t0);
        assert!(!stale_start.state_changed);
        assert_eq!(mgr.active_participant_count(), 0);

        // Newer start at ts=250 is accepted
        let fresh_start = mgr.on_typing(evt("19:grp", "u1", "Ana", true, Some(250)), t0);
        assert!(fresh_start.state_changed);

        // Stale clear at ts=220 does not clear start at ts=250
        let stale_clear = mgr.on_typing(evt("19:grp", "u1", "Ana", false, Some(220)), t0);
        assert!(!stale_clear.state_changed);
        assert_eq!(mgr.active_participant_count(), 1);
    }

    #[test]
    fn incoming_message_clears_only_the_sending_participant() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        mgr.on_typing(evt("19:grp", "u1", "Ana", true, Some(100)), t0);
        mgr.on_typing(evt("19:grp", "u2", "Bruno", true, Some(101)), t0);

        let cleared = mgr.on_message_received(
            "19:grp",
            "8:orgid:U1",
            Some(110),
            t0 + Duration::from_secs(1),
        );
        assert!(cleared.state_changed);
        let remaining = mgr.participants_for("19:grp");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].participant_id, "u2");
    }

    #[test]
    fn clear_all_purges_state_for_disconnect_logout_and_account_switch() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        mgr.on_typing(evt("19:a", "u1", "Ana", true, Some(10)), t0);
        mgr.on_typing(evt("19:b", "u2", "Bruno", true, Some(11)), t0);
        assert!(mgr.clear_all());
        assert!(!mgr.clear_all());
        assert_eq!(mgr.active_conversation_count(), 0);
        assert_eq!(mgr.active_participant_count(), 0);
        assert_eq!(mgr.clear_guard_count(), 0);
        assert_eq!(mgr.next_expiration(), None);
    }

    #[test]
    fn sustained_burst_leaves_zero_memory_growth_after_expiry() {
        let mut mgr = TypingManager::with_ttl(Duration::from_secs(8));
        let mut now = Instant::now();

        for cycle in 0..1_000 {
            let chat = format!("19:chat-{cycle}");
            let user = format!("user-{cycle}");
            mgr.on_typing(
                evt(&chat, &user, "Pessoa", true, Some(cycle as i64 * 10)),
                now,
            );
            if cycle % 3 == 0 {
                mgr.on_typing(
                    evt(&chat, &user, "Pessoa", false, Some(cycle as i64 * 10 + 1)),
                    now,
                );
            }
            now += Duration::from_secs(1);
            mgr.expire_due(now);
        }

        // Advance past TTL*2 so every entry and clear-guard expires completely.
        now += Duration::from_secs(20);
        mgr.expire_due(now);
        assert_eq!(mgr.active_conversation_count(), 0);
        assert_eq!(mgr.active_participant_count(), 0);
        assert_eq!(mgr.clear_guard_count(), 0);
    }

    #[test]
    fn disconnect_clears_and_reconnect_restores_monitoring() {
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        mgr.on_typing(evt("19:chat-a", "u1", "Ana", true, Some(10)), t0);
        mgr.on_typing(evt("19:chat-b", "u2", "Bruno", true, Some(11)), t0);
        assert_eq!(mgr.active_conversation_count(), 2);

        // Simulated transport disconnect
        assert!(mgr.clear_all());
        assert_eq!(mgr.active_conversation_count(), 0);

        // Simulated reconnect: fresh typing events resume cleanly
        let resumed = mgr.on_typing(
            evt("19:chat-a", "u1", "Ana", true, Some(12)),
            t0 + Duration::from_secs(2),
        );
        assert!(resumed.state_changed);
        assert_eq!(mgr.participants_for("19:chat-a").len(), 1);
    }

    #[tokio::test]
    async fn centralized_scheduler_expires_without_per_event_timers() {
        use std::sync::{Arc, Mutex};
        use tokio::sync::{Notify, watch};

        let mgr = Arc::new(Mutex::new(TypingManager::with_ttl(Duration::from_millis(
            60,
        ))));
        let notify = Arc::new(Notify::new());
        let (stop_tx, mut stop_rx) = watch::channel(false);

        let worker_mgr = mgr.clone();
        let worker_notify = notify.clone();
        let worker = tokio::spawn(async move {
            loop {
                let deadline = worker_mgr.lock().unwrap().next_expiration();
                match deadline {
                    None => tokio::select! {
                        _ = stop_rx.changed() => break,
                        _ = worker_notify.notified() => {}
                    },
                    Some(dl) => tokio::select! {
                        _ = stop_rx.changed() => break,
                        _ = worker_notify.notified() => {}
                        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(dl)) => {
                            let _ = worker_mgr.lock().unwrap().expire_due(Instant::now());
                        }
                    },
                }
            }
        });

        {
            let now = Instant::now();
            let mut m = mgr.lock().unwrap();
            m.on_typing(evt("19:a", "u1", "Ana", true, None), now);
            m.on_typing(evt("19:b", "u2", "Bruno", true, None), now);
        }
        notify.notify_one();

        tokio::time::sleep(Duration::from_millis(120)).await;
        {
            let m = mgr.lock().unwrap();
            assert_eq!(m.active_conversation_count(), 0);
            assert_eq!(m.active_participant_count(), 0);
        }

        let _ = stop_tx.send(true);
        worker.await.unwrap();
    }
}
