// Opt-in profiling fields are intentionally compiled out by the default build.
#![cfg_attr(
    not(feature = "dev-profiling"),
    allow(unused_variables, unused_assignments)
)]

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

#[cfg(feature = "dev-profiling")]
macro_rules! notification_profile {
    ($level:ident, $($fields:tt)*) => {
        tracing::$level!(target: "superior_teams::notifications", $($fields)*);
    };
}

#[cfg(not(feature = "dev-profiling"))]
macro_rules! notification_profile {
    ($level:ident, $($fields:tt)*) => {};
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct NotificationPreferences {
    pub mentions_only: bool,
    pub preview: bool,
    pub sound: bool,
    pub mute_during_calls: bool,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            mentions_only: false,
            preview: false,
            sound: true,
            mute_during_calls: false,
        }
    }
}

pub(crate) struct IncomingMessage {
    pub generation: u64,
    pub chat_id: String,
    pub message_id: String,
    pub title: String,
    pub sender_name: String,
    pub sender_id: Option<String>,
    pub preview: String,
    pub mentioned: bool,
    pub muted: bool,
}

pub(crate) enum ChatNotificationUpdate {
    Incoming(IncomingMessage),
    Read(String),
}

impl IncomingMessage {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn allows(&self, preferences: NotificationPreferences) -> bool {
        let allowed = self.mentioned || (!self.muted && !preferences.mentions_only);
        notification_profile!(
            debug,
            stage = "notification_policy_evaluated",
            allowed,
            mentioned = self.mentioned,
            muted = self.muted,
            mentions_only = preferences.mentions_only,
            "incoming notification policy evaluated"
        );
        allowed
    }
}

#[derive(Clone)]
pub(crate) enum Target {
    Message {
        chat_id: String,
        message_id: String,
        title: String,
    },
    Call(String),
    #[cfg(target_os = "linux")]
    IncomingCallTest(String),
    #[cfg(target_os = "linux")]
    Meeting(String),
    #[cfg(target_os = "linux")]
    Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(target_os = "macos")]
pub(crate) enum NotificationAuthorization {
    NotDetermined,
    Denied,
    Enabled,
    EnabledWithoutAlerts,
    Unavailable,
}

#[derive(Clone)]
pub(crate) struct Notice {
    pub id: String,
    pub title: String,
    pub body: String,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub sender_name: Option<String>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub sender_id: Option<String>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub preview_enabled: bool,
    /// True only for a chat message; test and call notices may carry text
    /// unrelated to private message contents.
    pub is_message: bool,
    pub sound: bool,
    pub call: bool,
    pub actions: Vec<(&'static str, String)>,
}

impl Notice {
    /// Remove private message text before a platform backend sees the notice.
    pub(crate) fn sanitize_hidden_message_preview(&mut self, fallback_body: &str) {
        if !self.is_message || self.preview_enabled {
            return;
        }
        self.title = self.sender_name.clone().unwrap_or_default();
        self.body = fallback_body.to_owned();
        self.actions.retain(|(action, _)| *action != "reply");
    }
}

pub(crate) enum DesktopEvent {
    Action {
        id: String,
        action: String,
        reply: Option<String>,
    },
    Closed(String),
    TimeoutPaused {
        id: String,
        paused: bool,
    },
    Shown(String),
    /// A custom window could not be created or placed; dispatch the retained
    /// sanitized notice through the native backend.
    CustomFailed(String),
    /// The optional XWayland renderer could not create or place its window.
    CustomUnavailable(String),
    #[cfg(target_os = "linux")]
    GnomeFinished(String),
    #[cfg(target_os = "linux")]
    GnomeDraftChanged {
        id: String,
        in_progress: bool,
    },
}

const STACK_LIMIT: usize = 3;
const QUEUE_LIMIT: usize = 64;
const HISTORY_LIMIT: usize = 256;
pub(crate) const GNOME_BANNER_MAX_AGE: Duration = Duration::from_secs(35);
const GNOME_QUEUE_LIMIT: usize = 16;
const GNOME_GROUP_WINDOW: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct NotificationQueue {
    waiting: VecDeque<(Notice, Target, Instant)>,
    visible: Vec<String>,
    gnome_slot: Option<String>,
    history: VecDeque<String>,
    targets: HashMap<String, Target>,
    unread: HashMap<String, String>,
}

impl NotificationQueue {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn push(&mut self, notice: Notice, target: Target, gnome: bool) -> Option<String> {
        #[cfg(feature = "dev-profiling")]
        let waiting_before = self.waiting.len();
        #[cfg(feature = "dev-profiling")]
        let category = if notice.call { "call" } else { "message" };
        let now = Instant::now();
        if gnome
            && let Target::Message { chat_id, .. } = &target
            && let Some(item) = self.waiting.iter_mut().rev().find(|(_, queued_target, received)| {
                now.duration_since(*received) <= GNOME_GROUP_WINDOW
                    && matches!(queued_target, Target::Message { chat_id: queued_chat, .. } if queued_chat == chat_id)
            })
        {
            // Only pending banners can be replaced. The latest notice and its
            // action target travel together, including the actual sender.
            return Some(std::mem::replace(item, (notice, target, now)).0.id);
        }
        let limit = if gnome {
            GNOME_QUEUE_LIMIT
        } else {
            QUEUE_LIMIT
        };
        let dropped = (self.waiting.len() >= limit)
            .then(|| self.waiting.pop_front())
            .flatten();
        self.waiting.push_back((notice, target, now));
        notification_profile!(
            debug,
            stage = "notification_queued",
            category,
            waiting_before,
            waiting_after = self.waiting.len(),
            dropped_oldest = dropped.is_some(),
            "desktop notification queued"
        );
        dropped.map(|(dropped, _, _)| dropped.id)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn next(&mut self, gnome: bool) -> Option<(Notice, Option<String>, Duration)> {
        if (gnome && self.gnome_slot.is_some()) || (!gnome && self.visible.len() >= STACK_LIMIT) {
            notification_profile!(
                debug,
                stage = "notification_presented",
                outcome = "visible_stack_full",
                visible = self.visible.len(),
                waiting = self.waiting.len(),
                "desktop notification presentation deferred"
            );
            return None;
        }
        let (notice, target, received) = match self.waiting.pop_front() {
            Some(item) => item,
            None => {
                notification_profile!(
                    debug,
                    stage = "notification_presented",
                    outcome = "queue_empty",
                    visible = self.visible.len(),
                    "desktop notification queue empty"
                );
                return None;
            }
        };
        self.visible.push(notice.id.clone());
        if gnome {
            self.gnome_slot = Some(notice.id.clone());
        }
        let evicted = self.remember(notice.id.clone(), target);
        notification_profile!(
            debug,
            stage = "notification_presented",
            outcome = "selected_for_display",
            visible = self.visible.len(),
            waiting = self.waiting.len(),
            history_eviction = evicted.is_some(),
            "desktop notification selected for display"
        );
        Some((notice, evicted, received.elapsed()))
    }

    #[cfg(target_os = "linux")]
    pub fn expire_gnome_banners(&mut self, now: Instant) -> Vec<String> {
        let mut expired = Vec::new();
        self.waiting.retain(|(notice, _, received)| {
            if now.duration_since(*received) < GNOME_BANNER_MAX_AGE {
                return true;
            }
            expired.push(notice.id.clone());
            false
        });
        expired
    }

    #[cfg(target_os = "linux")]
    pub fn gnome_slot(&self) -> Option<&str> {
        self.gnome_slot.as_deref()
    }

    #[cfg(target_os = "linux")]
    pub fn finish_gnome(&mut self, id: &str) -> bool {
        if self.gnome_slot() != Some(id) {
            return false;
        }
        self.gnome_slot = None;
        self.release_slot(id);
        true
    }
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn remember(&mut self, id: String, target: Target) -> Option<String> {
        self.targets.insert(id.clone(), target);
        self.history.push_back(id);
        let evicted = (self.history.len() > HISTORY_LIMIT).then(|| {
            let id = self.history.pop_front().expect("history exceeds its limit");
            self.targets.remove(&id);
            id
        });
        notification_profile!(
            debug,
            stage = "notification_target_remembered",
            history = self.history.len(),
            targets = self.targets.len(),
            evicted = evicted.is_some(),
            "desktop notification target stored"
        );
        evicted
    }

    pub fn target(&self, id: &str) -> Option<&Target> {
        self.targets.get(id)
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "windows",
        all(target_os = "macos", feature = "dev-profiling")
    ))]
    pub fn visible_count(&self) -> usize {
        self.visible.len()
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn release_slot(&mut self, id: &str) {
        self.visible.retain(|item| item != id);
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn shown(&mut self, id: &str) -> bool {
        let Some(Target::Message { chat_id, .. }) = self.targets.get(id) else {
            return false;
        };
        if self.unread.len() >= HISTORY_LIMIT {
            notification_profile!(
                warn,
                stage = "notification_shown",
                outcome = "unread_history_full",
                unread = self.unread.len(),
                "shown notification was not added to local unread history"
            );
            return true;
        }
        self.unread.insert(id.to_owned(), chat_id.clone());
        notification_profile!(
            debug,
            stage = "notification_shown",
            outcome = "tracked_unread",
            unread = self.unread.len(),
            "shown notification tracked as unread"
        );
        true
    }

    pub fn badge(&self) -> usize {
        self.unread.len()
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn remove(&mut self, id: &str) {
        self.waiting.retain(|(notice, _, _)| notice.id != id);
        self.release_slot(id);
        self.history.retain(|item| item != id);
        self.targets.remove(id);
        notification_profile!(
            debug,
            stage = "notification_removed",
            visible = self.visible.len(),
            waiting = self.waiting.len(),
            unread = self.unread.len(),
            "desktop notification removed from local queue"
        );
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn read_chat(&mut self, chat: &str, protected: Option<&str>) -> Vec<String> {
        let waiting_before = self.waiting.len();
        let unread_before = self.unread.len();
        let for_chat =
            |target: &Target| matches!(target, Target::Message { chat_id, .. } if chat_id == chat);
        self.waiting.retain(|(_, target, _)| !for_chat(target));
        self.unread.retain(|_, chat_id| chat_id != chat);
        let ids: Vec<_> = self
            .targets
            .iter()
            .filter(|(id, target)| Some(id.as_str()) != protected && for_chat(target))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.remove(id);
        }
        notification_profile!(
            debug,
            stage = "chat_notifications_cleared",
            removed = ids.len(),
            waiting_before,
            waiting_after = self.waiting.len(),
            unread_before,
            unread_after = self.unread.len(),
            "notifications cleared after chat was read"
        );
        ids
    }

    pub fn clear_pending_messages(&mut self) {
        self.waiting
            .retain(|(_, target, _)| !matches!(target, Target::Message { .. }));
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn clear_messages(&mut self) -> Vec<String> {
        self.clear_pending_messages();
        let ids: Vec<_> = self
            .targets
            .iter()
            .filter(|(_, target)| matches!(target, Target::Message { .. }))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.remove(id);
        }
        notification_profile!(
            debug,
            stage = "message_notifications_cleared",
            removed = ids.len(),
            waiting = self.waiting.len(),
            unread = self.unread.len(),
            "message notifications cleared"
        );
        ids
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub fn reset(&mut self) -> Vec<String> {
        let ids = self.targets.keys().cloned().collect();
        notification_profile!(
            info,
            stage = "notification_queue_reset",
            targets = self.targets.len(),
            waiting = self.waiting.len(),
            visible = self.visible.len(),
            unread = self.unread.len(),
            "notification state reset"
        );
        *self = Self {
            gnome_slot: self.gnome_slot.take(),
            ..Self::default()
        };
        ids
    }
}
