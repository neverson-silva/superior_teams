//! Dynamic Unified Presence subscription tracker (`PresenceManager`).
//!
//! Keeps an incrementally updated set of watched user MRIs (visible chats,
//! search results, meeting rosters, current user) and computes minimal
//! `(add, remove)` deltas for UPS pub/sub over Trouter with ZERO polling.

// Opt-in profiling fields are intentionally compiled out by the default build.
#![cfg_attr(
    not(feature = "dev-profiling"),
    allow(unused_variables, unused_assignments)
)]

use std::collections::{HashSet, VecDeque};

use crate::infrastructure::remote::teams_presence::normalize_id;

pub const MAX_WATCHED_USERS: usize = 400;

#[cfg(feature = "dev-profiling")]
macro_rules! presence_manager_profile {
    ($level:ident, $($fields:tt)*) => {
        tracing::$level!(target: "superior_teams::presence_manager", $($fields)*);
    };
}

#[cfg(not(feature = "dev-profiling"))]
macro_rules! presence_manager_profile {
    ($level:ident, $($fields:tt)*) => {};
}

#[derive(Default)]
pub struct PresenceManager {
    watched: HashSet<String>,
    order: VecDeque<String>,
}

impl PresenceManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers additional user IDs to watch and returns ONLY the newly added
    /// normalized UUIDs that need a `subscriptionsToAdd` delta.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn watch_users<I, S>(&mut self, ids: I) -> Vec<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.watch_users_bounded(ids).0
    }

    /// Registers additional user IDs with an LRU cap of [`MAX_WATCHED_USERS`],
    /// returning `(added, evicted)` deltas so Trouter also unsubscribes stale peers.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn watch_users_bounded<I, S>(&mut self, ids: I) -> (Vec<String>, Vec<String>)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        #[cfg(feature = "dev-profiling")]
        let started = std::time::Instant::now();
        #[cfg(feature = "dev-profiling")]
        let watched_before = self.watched.len();
        let mut added = Vec::new();
        for raw in ids {
            let norm = normalize_id(raw.as_ref());
            if !uuid::Uuid::parse_str(&norm).is_ok() {
                continue;
            }
            if self.watched.insert(norm.clone()) {
                self.order.push_back(norm.clone());
                added.push(norm);
            } else if self.order.back().map(String::as_str) != Some(norm.as_str()) {
                self.order.retain(|existing| existing != &norm);
                self.order.push_back(norm);
            }
        }
        let mut evicted = Vec::new();
        while self.watched.len() > MAX_WATCHED_USERS {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if self.watched.remove(&oldest) {
                if let Some(pos) = added.iter().position(|id| id == &oldest) {
                    added.swap_remove(pos);
                } else {
                    evicted.push(oldest);
                }
            }
        }
        added.sort_unstable();
        evicted.sort_unstable();
        presence_manager_profile!(
            debug,
            stage = "watch_set_updated",
            watched_before,
            watched_after = self.watched.len(),
            added = added.len(),
            evicted = evicted.len(),
            elapsed_us = started.elapsed().as_micros() as u64,
            "presence watch set updated"
        );
        (added, evicted)
    }

    /// Unregisters user IDs and returns ONLY those that were actually watched.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn unwatch_users<I, S>(&mut self, ids: I) -> Vec<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        #[cfg(feature = "dev-profiling")]
        let started = std::time::Instant::now();
        #[cfg(feature = "dev-profiling")]
        let watched_before = self.watched.len();
        let mut removed = Vec::new();
        for raw in ids {
            let norm = normalize_id(raw.as_ref());
            if self.watched.remove(&norm) {
                self.order.retain(|existing| existing != &norm);
                removed.push(norm);
            }
        }
        removed.sort_unstable();
        presence_manager_profile!(
            debug,
            stage = "watch_set_updated",
            operation = "remove",
            watched_before,
            watched_after = self.watched.len(),
            removed = removed.len(),
            elapsed_us = started.elapsed().as_micros() as u64,
            "presence watch set updated"
        );
        removed
    }

    /// Returns the full sorted snapshot of watched user IDs (used for full
    /// resubscription after reconnect or 30-minute lease renewal).
    pub fn snapshot(&self) -> Vec<String> {
        let mut out: Vec<String> = self.watched.iter().cloned().collect();
        out.sort_unstable();
        out
    }

    pub fn len(&self) -> usize {
        self.watched.len()
    }

    pub fn is_empty(&self) -> bool {
        self.watched.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_dynamic_deltas_and_normalizes_orgid_prefix() {
        let mut mgr = PresenceManager::new();
        let u1 = "11111111-1111-4111-8111-111111111111";
        let u2 = "22222222-2222-4222-8222-222222222222";

        let added1 = mgr.watch_users([format!("8:orgid:{u1}"), "not-a-uuid".into()]);
        assert_eq!(added1, vec![u1.to_owned()]);

        // Re-watching u1 alongside u2 emits ONLY u2 in the delta.
        let added2 = mgr.watch_users([u1.to_uppercase(), u2.to_owned()]);
        assert_eq!(added2, vec![u2.to_owned()]);
        assert_eq!(mgr.len(), 2);

        // Unwatching removes only present IDs.
        let removed = mgr.unwatch_users([u1, "33333333-3333-4333-8333-333333333333"]);
        assert_eq!(removed, vec![u1.to_owned()]);
        assert_eq!(mgr.snapshot(), vec![u2.to_owned()]);
    }

    #[test]
    fn evicts_oldest_watched_users_past_cap_and_returns_removed_delta() {
        let mut mgr = PresenceManager::new();
        let ids: Vec<String> = (0..(MAX_WATCHED_USERS + 5))
            .map(|idx| format!("11111111-1111-4111-8111-{idx:012}"))
            .collect();
        let (added, evicted) = mgr.watch_users_bounded(&ids);
        assert_eq!(mgr.len(), MAX_WATCHED_USERS);
        assert_eq!(added.len(), MAX_WATCHED_USERS);
        assert!(evicted.is_empty());

        let extra = "99999999-9999-4999-8999-999999999999";
        let (added2, evicted2) = mgr.watch_users_bounded([extra]);
        assert_eq!(mgr.len(), MAX_WATCHED_USERS);
        assert_eq!(added2, vec![extra.to_owned()]);
        assert_eq!(evicted2, vec![ids[5].clone()]);
    }
}
