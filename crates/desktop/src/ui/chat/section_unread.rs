use std::collections::{HashMap, HashSet};

const MUTED_SECTION_ID: &str = "system:muted-chats";

/// Cached unread state for one chat-list section. The badge counts distinct
/// unmuted conversations; title emphasis uses `has_unread`, including muted
/// conversations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SectionUnreadState {
    pub unread_conversation_count: usize,
    pub unmuted_unread_conversation_count: usize,
    pub muted_unread_conversation_count: usize,
}

impl SectionUnreadState {
    pub fn has_unread(self) -> bool {
        self.unread_conversation_count > 0
    }

    pub fn badge_count(self) -> usize {
        self.unmuted_unread_conversation_count
    }

    fn is_empty(self) -> bool {
        self.unread_conversation_count == 0
            && self.unmuted_unread_conversation_count == 0
            && self.muted_unread_conversation_count == 0
    }
}

pub(super) fn section_unread_badge_visible(expanded: bool, badge_count: usize) -> bool {
    !expanded && badge_count > 0
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ConversationContribution {
    section_id: String,
    unread: bool,
    muted: bool,
}

/// Maintains section totals by applying only changed conversation
/// contributions. `reconcile` is used when the existing catalog projection
/// supplies a fresh snapshot; direct read-state changes use `upsert`.
#[derive(Clone, Debug, Default)]
pub(super) struct SectionUnreadIndex {
    by_conversation: HashMap<String, ConversationContribution>,
    by_section: HashMap<String, SectionUnreadState>,
}

impl SectionUnreadIndex {
    pub fn state(&self, section_id: &str) -> SectionUnreadState {
        self.by_section.get(section_id).copied().unwrap_or_default()
    }

    pub fn upsert(&mut self, chat_id: &str, section_id: &str, unread: bool, muted: bool) {
        if chat_id.is_empty() || section_id.is_empty() {
            self.remove(chat_id);
            return;
        }

        if !unread {
            if let Some(previous) = self.by_conversation.remove(chat_id) {
                self.apply_contribution(&previous, false);
            }
            return;
        }
        let next = ConversationContribution {
            section_id: section_id.to_owned(),
            unread: true,
            muted: muted || section_id == MUTED_SECTION_ID,
        };
        if self.by_conversation.get(chat_id) == Some(&next) {
            return;
        }

        if let Some(previous) = self
            .by_conversation
            .insert(chat_id.to_owned(), next.clone())
        {
            self.apply_contribution(&previous, false);
        }
        self.apply_contribution(&next, true);
    }

    pub fn remove(&mut self, chat_id: &str) {
        if let Some(previous) = self.by_conversation.remove(chat_id) {
            self.apply_contribution(&previous, false);
        }
    }

    pub fn reconcile<'a>(
        &mut self,
        conversations: impl IntoIterator<Item = (&'a str, &'a str, bool, bool)>,
    ) {
        let mut seen = HashSet::<&'a str>::new();
        for (chat_id, section_id, unread, muted) in conversations {
            if seen.insert(chat_id) {
                self.upsert(chat_id, section_id, unread, muted);
            }
        }
        let removed = self
            .by_conversation
            .keys()
            .filter(|chat_id| !seen.contains(chat_id.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        for chat_id in removed {
            self.remove(&chat_id);
        }
    }

    fn apply_contribution(&mut self, contribution: &ConversationContribution, add: bool) {
        if !contribution.unread {
            return;
        }
        let section_id = contribution.section_id.as_str();
        if add {
            let state = self.by_section.entry(section_id.to_owned()).or_default();
            state.unread_conversation_count = state.unread_conversation_count.saturating_add(1);
            if contribution.muted {
                state.muted_unread_conversation_count =
                    state.muted_unread_conversation_count.saturating_add(1);
            } else {
                state.unmuted_unread_conversation_count =
                    state.unmuted_unread_conversation_count.saturating_add(1);
            }
        } else if let Some(state) = self.by_section.get_mut(section_id) {
            state.unread_conversation_count = state.unread_conversation_count.saturating_sub(1);
            if contribution.muted {
                state.muted_unread_conversation_count =
                    state.muted_unread_conversation_count.saturating_sub(1);
            } else {
                state.unmuted_unread_conversation_count =
                    state.unmuted_unread_conversation_count.saturating_sub(1);
            }
            if state.is_empty() {
                self.by_section.remove(section_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_state_separates_unread_conversations_from_badge_count() {
        let cases = [
            (0, 0, false, 0, 0, 0),
            (1, 0, true, 1, 1, 0),
            (3, 0, true, 3, 3, 0),
            (0, 1, true, 1, 0, 1),
            (0, 5, true, 5, 0, 5),
            (3, 5, true, 8, 3, 5),
            (10, 0, true, 10, 10, 0),
        ];

        for (case, (unmuted, muted, has_unread, total, badge, muted_total)) in
            cases.into_iter().enumerate()
        {
            let mut index = SectionUnreadIndex::default();
            for chat in 0..unmuted {
                index.upsert(&format!("normal-{chat}"), "section", true, false);
            }
            for chat in 0..muted {
                index.upsert(&format!("muted-{chat}"), "section", true, true);
            }

            let state = index.state("section");
            assert_eq!(state.has_unread(), has_unread, "case {case}");
            assert_eq!(state.unread_conversation_count, total, "case {case}");
            assert_eq!(state.badge_count(), badge, "case {case}");
            assert_eq!(
                state.muted_unread_conversation_count, muted_total,
                "case {case}"
            );
            assert_eq!(
                state.unread_conversation_count,
                state.unmuted_unread_conversation_count + state.muted_unread_conversation_count,
                "case {case} invariant"
            );
        }
    }

    #[test]
    fn repeated_messages_and_duplicate_updates_count_a_conversation_once() {
        let mut index = SectionUnreadIndex::default();
        index.upsert("chat-a", "chats", true, false);
        // More unread messages change the same bool contribution, not the total.
        for _ in 0..50 {
            index.upsert("chat-a", "chats", true, false);
        }

        assert_eq!(index.state("chats").unread_conversation_count, 1);
        assert_eq!(index.state("chats").badge_count(), 1);
    }

    #[test]
    fn muting_and_unmuting_move_one_badge_contribution_without_clearing_title_state() {
        let mut index = SectionUnreadIndex::default();
        index.upsert("chat-a", "chats", true, false);
        assert_eq!(index.state("chats").badge_count(), 1);

        index.upsert("chat-a", "chats", true, true);
        let muted = index.state("chats");
        assert!(muted.has_unread());
        assert_eq!(muted.badge_count(), 0);
        assert_eq!(muted.muted_unread_conversation_count, 1);

        index.upsert("chat-a", "chats", true, false);
        assert_eq!(index.state("chats").badge_count(), 1);
        assert_eq!(index.state("chats").muted_unread_conversation_count, 0);
    }

    #[test]
    fn marking_read_removes_the_last_unread_state_and_never_underflows() {
        let mut index = SectionUnreadIndex::default();
        index.upsert("chat-a", "chats", true, true);
        index.upsert("chat-a", "chats", false, true);
        index.upsert("chat-a", "chats", false, true);

        assert_eq!(index.state("chats"), SectionUnreadState::default());
    }

    #[test]
    fn moving_a_chat_updates_both_section_totals_without_duplication() {
        let mut index = SectionUnreadIndex::default();
        index.upsert("chat-a", "favorites", true, false);
        index.upsert("chat-a", "custom-project", true, false);

        assert_eq!(index.state("favorites"), SectionUnreadState::default());
        assert_eq!(index.state("custom-project").unread_conversation_count, 1);
        assert_eq!(index.state("custom-project").badge_count(), 1);
    }

    #[test]
    fn muted_section_is_not_badged_even_if_its_model_has_stale_mute_metadata() {
        let mut index = SectionUnreadIndex::default();
        index.upsert("chat-a", MUTED_SECTION_ID, true, false);

        let state = index.state(MUTED_SECTION_ID);
        assert!(state.has_unread());
        assert_eq!(state.badge_count(), 0);
        assert_eq!(state.muted_unread_conversation_count, 1);
    }

    #[test]
    fn reconcile_is_idempotent_prunes_removed_rows_and_matches_a_fresh_restart() {
        let rows = [
            ("chat-a", "favorites", true, false),
            ("chat-b", "favorites", true, true),
            ("chat-c", "custom", false, false),
        ];
        let mut live = SectionUnreadIndex::default();
        live.reconcile(rows);
        live.reconcile(rows);
        assert_eq!(live.state("favorites").unread_conversation_count, 2);
        assert_eq!(live.state("favorites").badge_count(), 1);

        let refreshed = [("chat-a", "favorites", false, false)];
        live.reconcile(refreshed);
        let mut restarted = SectionUnreadIndex::default();
        restarted.reconcile(refreshed);
        assert_eq!(live.state("favorites"), restarted.state("favorites"));
        assert_eq!(live.state("custom"), SectionUnreadState::default());
    }

    #[test]
    fn duplicate_catalog_rows_contribute_at_most_once() {
        let mut index = SectionUnreadIndex::default();
        index.reconcile([
            ("chat-a", "favorites", true, false),
            ("chat-a", "custom", true, false),
        ]);

        assert_eq!(index.state("favorites").unread_conversation_count, 1);
        assert_eq!(index.state("custom"), SectionUnreadState::default());
    }

    #[test]
    fn badge_is_visible_only_for_collapsed_sections_with_unmuted_unread_chats() {
        assert!(!section_unread_badge_visible(false, 0));
        assert!(section_unread_badge_visible(false, 3));
        assert!(!section_unread_badge_visible(true, 3));
    }
}
