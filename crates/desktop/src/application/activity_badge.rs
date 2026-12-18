use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ACTIVITY_FEED_CONVERSATION_ID: &str = "48:notifications";
pub const RAIL_BADGE_CAP: usize = 99;
pub const MAX_CACHED_ACTIVITY_ITEMS: usize = 600;

/// Bell (`consumptionhorizon`) and Mark-all-as-read (`consumptionHorizonBookmark`)
/// timestamps for Teams' `48:notifications` conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityHorizons {
    pub seen_ms: i64,
    pub bookmark_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct ActivityBadgeItem {
    pub message_id: String,
    pub activity_id: String,
    pub activity_type: String,
    pub activity_subtype: String,
    pub source_thread_id: String,
    pub source_message_id: Option<String>,
    pub source_user_id: Option<String>,
    pub source_user_name: String,
    pub preview: String,
    pub thread_topic: Option<String>,
    pub timestamp_ms: i64,
    pub version_ms: i64,
    pub read_flag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityFeedSnapshot {
    #[serde(default)]
    pub items: Vec<ActivityBadgeItem>,
    #[serde(default)]
    pub horizons: ActivityHorizons,
    /// Local bell horizon advanced when the Activity page is opened.
    #[serde(default)]
    pub seen_locally_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityRealtimeUpdate {
    Updated { bell_count: usize },
    NeedsRemoteRefresh,
}

/// Formats a sidebar rail badge count following Microsoft Teams desktop/web:
/// `0` hides the badge, `1..=99` renders the number, and `> 99` caps at `"99+"`.
pub fn format_rail_badge_count(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=RAIL_BADGE_CAP => Some(count.to_string()),
        _ => Some(format!("{RAIL_BADGE_CAP}+")),
    }
}

impl ActivityFeedSnapshot {
    /// Teams `isActivityRead`: an item counts as read if its `isread` flag is true
    /// or its version is covered by `consumptionHorizonBookmark`.
    pub fn is_read(&self, item: &ActivityBadgeItem) -> bool {
        item.read_flag || self.horizons.bookmark_ms >= item.version_ms
    }

    /// Teams `getUnreadMetadataInfo`: unread AND strictly newer than `seen_ms`
    /// (`consumptionhorizon`) and the local horizon set when Activity is opened.
    pub fn counts_for_bell(&self, item: &ActivityBadgeItem) -> bool {
        !self.is_read(item) && item.timestamp_ms > self.horizons.seen_ms.max(self.seen_locally_ms)
    }

    pub fn bell_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| self.counts_for_bell(item))
            .count()
    }

    /// Teams clears the Activity bell when the feed is opened without marking
    /// every feed row as read. Persist this local horizon across refreshes.
    pub fn mark_seen_locally(&mut self, seen_at_ms: i64) -> bool {
        if self.bell_count() == 0 || seen_at_ms <= self.seen_locally_ms {
            return false;
        }
        self.seen_locally_ms = seen_at_ms;
        true
    }

    pub fn preserve_local_seen_from(&mut self, previous: &Self) {
        self.seen_locally_ms = self.seen_locally_ms.max(previous.seen_locally_ms);
    }

    /// Replaces the local snapshot with a freshly synced server state while keeping
    /// newest items first and capping cached items cleanly.
    pub fn replace_from_remote(
        &mut self,
        items: Vec<ActivityBadgeItem>,
        horizons: ActivityHorizons,
    ) {
        self.horizons.seen_ms = horizons.seen_ms.max(0);
        self.horizons.bookmark_ms = horizons.bookmark_ms.max(0);
        self.items.clear();
        self.upsert_items(items);
    }

    pub fn upsert_items(&mut self, items: Vec<ActivityBadgeItem>) {
        for item in items {
            if let Some(existing) = self
                .items
                .iter_mut()
                .find(|existing| existing.message_id == item.message_id)
            {
                existing.timestamp_ms = item.timestamp_ms.max(existing.timestamp_ms);
                existing.version_ms = item.version_ms.max(existing.version_ms);
                existing.read_flag = item.read_flag;
                if !item.activity_id.is_empty() {
                    existing.activity_id = item.activity_id;
                }
                if !item.activity_type.is_empty() {
                    existing.activity_type = item.activity_type;
                }
                if !item.activity_subtype.is_empty() {
                    existing.activity_subtype = item.activity_subtype;
                }
                if !item.source_thread_id.is_empty() {
                    existing.source_thread_id = item.source_thread_id;
                }
                existing.source_message_id =
                    item.source_message_id.or(existing.source_message_id.take());
                existing.source_user_id = item.source_user_id.or(existing.source_user_id.take());
                if !item.source_user_name.is_empty() {
                    existing.source_user_name = item.source_user_name;
                }
                if !item.preview.is_empty() {
                    existing.preview = item.preview;
                }
                existing.thread_topic = item.thread_topic.or(existing.thread_topic.take());
            } else {
                self.items.push(item);
            }
        }
        self.sort_and_bound();
    }

    fn sort_and_bound(&mut self) {
        self.items.sort_by(|left, right| {
            right
                .timestamp_ms
                .cmp(&left.timestamp_ms)
                .then_with(|| right.version_ms.cmp(&left.version_ms))
                .then_with(|| right.message_id.cmp(&left.message_id))
        });
        let mut seen = HashSet::with_capacity(self.items.len());
        self.items
            .retain(|item| seen.insert(item.message_id.clone()));
        if self.items.len() > MAX_CACHED_ACTIVITY_ITEMS {
            self.items.truncate(MAX_CACHED_ACTIVITY_ITEMS);
        }
    }

    /// Applies an incoming Trouter realtime payload targeting `48:notifications`.
    /// Returns [`ActivityRealtimeUpdate::NeedsRemoteRefresh`] only when the frame
    /// lacks inline properties needed to update the unread bell count locally.
    pub fn apply_realtime_event(
        &mut self,
        kind: &str,
        message_id_hint: Option<&str>,
        inline_resource: Option<&Value>,
    ) -> ActivityRealtimeUpdate {
        let Some(resource) = inline_resource else {
            return ActivityRealtimeUpdate::NeedsRemoteRefresh;
        };

        if kind == "read_receipt" {
            let Some(parsed) = parse_activity_horizons_from_properties(resource) else {
                return ActivityRealtimeUpdate::NeedsRemoteRefresh;
            };
            if let Some(seen) = parsed.seen_ms {
                self.horizons.seen_ms = self.horizons.seen_ms.max(seen);
            }
            if let Some(bookmark) = parsed.bookmark_ms {
                self.horizons.bookmark_ms = self.horizons.bookmark_ms.max(bookmark);
            }
            return ActivityRealtimeUpdate::Updated {
                bell_count: self.bell_count(),
            };
        }

        if matches!(kind, "new_message" | "message_update") {
            // Check horizon updates embedded in a properties payload, if any.
            if let Some(parsed_horizons) = parse_activity_horizons_from_properties(resource) {
                if let Some(seen) = parsed_horizons.seen_ms {
                    self.horizons.seen_ms = self.horizons.seen_ms.max(seen);
                }
                if let Some(bookmark) = parsed_horizons.bookmark_ms {
                    self.horizons.bookmark_ms = self.horizons.bookmark_ms.max(bookmark);
                }
            }

            if is_deleted_activity_message(resource) {
                if let Some(id) =
                    resource_message_id(resource).or_else(|| message_id_hint.map(str::to_owned))
                {
                    self.items.retain(|item| item.message_id != id);
                    return ActivityRealtimeUpdate::Updated {
                        bell_count: self.bell_count(),
                    };
                }
                return ActivityRealtimeUpdate::NeedsRemoteRefresh;
            }

            if let Some(item) = parse_activity_badge_item(resource) {
                self.upsert_items(vec![item]);
                return ActivityRealtimeUpdate::Updated {
                    bell_count: self.bell_count(),
                };
            }

            // MessageUpdate might carry only `{ id, properties: { isread: true } }`
            // without repeating the full `activity` object. Handle that inline too.
            if kind == "message_update"
                && let Some(id) =
                    resource_message_id(resource).or_else(|| message_id_hint.map(str::to_owned))
                && let Some(properties) = resource.get("properties")
                && let Some(read_val) = ci_property(properties, "isread")
                && let Some(existing) = self.items.iter_mut().find(|item| item.message_id == id)
            {
                existing.read_flag = parse_bool_flag(read_val);
                if let Some(ver) = resource.get("version").and_then(parse_timestamp_ms) {
                    existing.version_ms = existing.version_ms.max(ver);
                }
                return ActivityRealtimeUpdate::Updated {
                    bell_count: self.bell_count(),
                };
            }

            return ActivityRealtimeUpdate::NeedsRemoteRefresh;
        }

        ActivityRealtimeUpdate::NeedsRemoteRefresh
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParsedHorizonDeltas {
    seen_ms: Option<i64>,
    bookmark_ms: Option<i64>,
}

fn parse_activity_horizons_from_properties(container: &Value) -> Option<ParsedHorizonDeltas> {
    let properties = container.get("properties").unwrap_or(container);
    let seen_ms = ci_property(properties, "consumptionhorizon")
        .and_then(Value::as_str)
        .and_then(horizon_parts)
        .map(|(arrival, _)| arrival);
    let bookmark_ms = ci_property(properties, "consumptionHorizonBookmark")
        .and_then(Value::as_str)
        .and_then(horizon_parts)
        .map(|(arrival, timestamp)| if arrival == 0 { timestamp } else { arrival });
    if seen_ms.is_none() && bookmark_ms.is_none() {
        return None;
    }
    Some(ParsedHorizonDeltas {
        seen_ms,
        bookmark_ms,
    })
}

pub fn parse_activity_horizons(conversation: &Value) -> ActivityHorizons {
    let parsed = parse_activity_horizons_from_properties(conversation);
    ActivityHorizons {
        seen_ms: parsed.and_then(|value| value.seen_ms).unwrap_or(0).max(0),
        bookmark_ms: parsed
            .and_then(|value| value.bookmark_ms)
            .unwrap_or(0)
            .max(0),
    }
}

pub fn parse_activity_messages_page(body: &Value) -> Option<Vec<ActivityBadgeItem>> {
    let messages = body.get("messages")?.as_array()?;
    Some(
        messages
            .iter()
            .filter_map(parse_activity_badge_item)
            .collect(),
    )
}

pub fn parse_activity_badge_item(message: &Value) -> Option<ActivityBadgeItem> {
    let properties = message.get("properties")?;
    if is_deleted_activity_message(message) {
        return None;
    }
    // Real feed items carry an `activity` payload (object or JSON string).
    let activity = object_property(properties, "activity")?;
    // Require `activityType` to exclude non-activity system artifacts.
    let _activity_type = activity.get("activityType").and_then(id_text)?;
    let message_id = resource_message_id(message)?;
    let version_ms = message
        .get("version")
        .and_then(parse_timestamp_ms)
        .unwrap_or_default();
    let timestamp_ms = activity
        .get("activityTimestamp")
        .and_then(parse_timestamp_ms)
        .or_else(|| {
            message
                .get("originalarrivaltime")
                .and_then(parse_timestamp_ms)
        })
        .unwrap_or(version_ms);
    let read_flag = ci_property(properties, "isread")
        .map(parse_bool_flag)
        .unwrap_or(false);
    let activity_id = activity
        .get("activityId")
        .and_then(id_text)
        .unwrap_or_else(|| message_id.clone());

    Some(ActivityBadgeItem {
        message_id,
        activity_id,
        activity_type: activity
            .get("activityType")
            .and_then(id_text)
            .unwrap_or_default(),
        activity_subtype: activity
            .get("activitySubtype")
            .and_then(id_text)
            .unwrap_or_default(),
        source_thread_id: activity
            .get("sourceThreadId")
            .and_then(id_text)
            .unwrap_or_default(),
        source_message_id: activity.get("sourceMessageId").and_then(id_text),
        source_user_id: activity.get("sourceUserId").and_then(id_text),
        source_user_name: activity
            .get("sourceUserImDisplayName")
            .and_then(id_text)
            .unwrap_or_default(),
        preview: activity
            .get("messagePreview")
            .and_then(id_text)
            .unwrap_or_default(),
        thread_topic: activity.get("sourceThreadTopic").and_then(id_text),
        timestamp_ms,
        version_ms,
        read_flag,
    })
}

fn is_deleted_activity_message(message: &Value) -> bool {
    let Some(properties) = message.get("properties") else {
        return false;
    };
    ci_property(properties, "deletetime").is_some_and(|value| !value.is_null())
}

fn resource_message_id(message: &Value) -> Option<String> {
    message
        .get("id")
        .or_else(|| message.get("clientmessageid"))
        .and_then(id_text)
}

fn object_property(properties: &Value, key: &str) -> Option<Value> {
    match ci_property(properties, key)? {
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object),
        other if other.is_object() => Some(other.clone()),
        _ => None,
    }
}

fn ci_property<'a>(properties: &'a Value, expected_key: &str) -> Option<&'a Value> {
    let map = properties.as_object()?;
    if let Some(exact) = map.get(expected_key) {
        return Some(exact);
    }
    map.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(expected_key))
        .map(|(_, value)| value)
}

fn parse_bool_flag(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::String(text) => text.trim().eq_ignore_ascii_case("true"),
        Value::Number(number) => number.as_i64().is_some_and(|value| value != 0),
        _ => false,
    }
}

fn horizon_parts(text: &str) -> Option<(i64, i64)> {
    let mut parts = text.split(';');
    let arrival = parts.next()?.trim().parse::<i64>().ok()?;
    let timestamp = parts.next()?.trim().parse::<i64>().ok()?;
    Some((arrival, timestamp))
}

fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn parse_timestamp_ms(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok())),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(integer) = trimmed.parse::<i64>() {
                return Some(integer);
            }
            chrono::DateTime::parse_from_rfc3339(trimmed)
                .ok()
                .map(|dt| dt.timestamp_millis())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_rail_badges_with_teams_99_plus_cap() {
        assert_eq!(format_rail_badge_count(0), None);
        assert_eq!(format_rail_badge_count(1), Some("1".into()));
        assert_eq!(format_rail_badge_count(99), Some("99".into()));
        assert_eq!(format_rail_badge_count(100), Some("99+".into()));
        assert_eq!(format_rail_badge_count(420), Some("99+".into()));
    }

    #[test]
    fn activity_bell_count_respects_seen_horizon_bookmark_read_flag_and_deletetime() {
        let conv = json!({
            "id": "48:notifications",
            "properties": {
                "consumptionhorizon": "1000;1000;1000",
                "consumptionHorizonBookmark": "0;1500;0"
            }
        });
        let horizons = parse_activity_horizons(&conv);
        assert_eq!(
            horizons,
            ActivityHorizons {
                seen_ms: 1000,
                bookmark_ms: 1500
            }
        );

        let page = json!({
            "messages": [
                // 1) Newer than seen(1000) & version > bookmark(1500) & unread -> COUNTS
                {
                    "id": "m1",
                    "version": 2000,
                    "properties": {
                        "activity": {
                            "activityType": "mention",
                            "activityTimestamp": "2026-01-01T00:00:02.000Z"
                        }
                    }
                },
                // 2) Timestamp older than seen(1000) -> does NOT count for bell
                {
                    "id": "m2",
                    "version": 2100,
                    "properties": {
                        "activity": json!({
                            "activityType": "reaction",
                            "activityTimestamp": 900
                        }).to_string()
                    }
                },
                // 3) Version <= bookmark(1500) -> already marked all read
                {
                    "id": "m3",
                    "version": 1500,
                    "properties": {
                        "activity": {
                            "activityType": "reply",
                            "activityTimestamp": 3000
                        }
                    }
                },
                // 4) Explicitly marked isread: "true" -> does NOT count
                {
                    "id": "m4",
                    "version": 2500,
                    "properties": {
                        "isread": "true",
                        "activity": {
                            "activityType": "mention",
                            "activityTimestamp": 3000
                        }
                    }
                },
                // 5) Deleted item -> ignored
                {
                    "id": "m5",
                    "version": 2600,
                    "properties": {
                        "deletetime": "1797000000000",
                        "activity": {
                            "activityType": "mention",
                            "activityTimestamp": 3000
                        }
                    }
                }
            ]
        });

        let items = parse_activity_messages_page(&page).unwrap();
        assert_eq!(items.len(), 4);

        let mut snapshot = ActivityFeedSnapshot::default();
        snapshot.replace_from_remote(items, horizons);
        assert_eq!(snapshot.bell_count(), 1);
    }

    #[test]
    fn opening_activity_clears_bell_without_marking_rows_read() {
        let mut snapshot = ActivityFeedSnapshot {
            items: vec![ActivityBadgeItem {
                message_id: "activity-1".into(),
                timestamp_ms: 2_000,
                version_ms: 2_000,
                ..ActivityBadgeItem::default()
            }],
            ..ActivityFeedSnapshot::default()
        };

        assert_eq!(snapshot.bell_count(), 1);
        assert!(snapshot.mark_seen_locally(3_000));
        assert_eq!(snapshot.bell_count(), 0);
        assert!(!snapshot.is_read(&snapshot.items[0]));
    }

    #[test]
    fn remote_activity_refresh_keeps_the_local_seen_horizon() {
        let mut previous = ActivityFeedSnapshot {
            items: vec![ActivityBadgeItem {
                message_id: "activity-1".into(),
                timestamp_ms: 2_000,
                version_ms: 2_000,
                ..ActivityBadgeItem::default()
            }],
            ..ActivityFeedSnapshot::default()
        };
        assert!(previous.mark_seen_locally(3_000));

        let mut refreshed = ActivityFeedSnapshot::default();
        refreshed.replace_from_remote(previous.items.clone(), ActivityHorizons::default());
        refreshed.preserve_local_seen_from(&previous);

        assert_eq!(refreshed.bell_count(), 0);
        assert_eq!(refreshed.seen_locally_ms, 3_000);
    }

    #[test]
    fn realtime_trouter_updates_activity_bell_incrementally_across_insert_read_delete_and_horizon()
    {
        let mut snapshot = ActivityFeedSnapshot::default();
        snapshot.replace_from_remote(
            vec![ActivityBadgeItem {
                message_id: "m1".into(),
                timestamp_ms: 2000,
                version_ms: 2000,
                read_flag: false,
                ..ActivityBadgeItem::default()
            }],
            ActivityHorizons {
                seen_ms: 1000,
                bookmark_ms: 1000,
            },
        );
        assert_eq!(snapshot.bell_count(), 1);

        // New realtime activity push
        let update = snapshot.apply_realtime_event(
            "new_message",
            Some("m2"),
            Some(&json!({
                "id": "m2",
                "version": 3000,
                "properties": {
                    "activity": {
                        "activityType": "mention",
                        "activityTimestamp": 3000
                    }
                }
            })),
        );
        assert_eq!(update, ActivityRealtimeUpdate::Updated { bell_count: 2 });

        // Partial message_update marking m1 read without repeating activity object
        let update = snapshot.apply_realtime_event(
            "message_update",
            Some("m1"),
            Some(&json!({
                "id": "m1",
                "version": 3100,
                "properties": { "isread": true }
            })),
        );
        assert_eq!(update, ActivityRealtimeUpdate::Updated { bell_count: 1 });

        // New incoming activity m3, then deletion of m2
        let update = snapshot.apply_realtime_event(
            "new_message",
            Some("m3"),
            Some(&json!({
                "id": "m3",
                "version": 4000,
                "properties": {
                    "activity": {
                        "activityType": "reply",
                        "activityTimestamp": 4000
                    }
                }
            })),
        );
        assert_eq!(update, ActivityRealtimeUpdate::Updated { bell_count: 2 });

        let update = snapshot.apply_realtime_event(
            "message_update",
            Some("m2"),
            Some(&json!({
                "id": "m2",
                "properties": { "deletetime": "1797001000000" }
            })),
        );
        assert_eq!(update, ActivityRealtimeUpdate::Updated { bell_count: 1 });

        // Opening bell in official client sends consumptionhorizon -> clears m3
        let update = snapshot.apply_realtime_event(
            "read_receipt",
            None,
            Some(&json!({
                "properties": {
                    "consumptionhorizon": "4000;4000;m3"
                }
            })),
        );
        assert_eq!(update, ActivityRealtimeUpdate::Updated { bell_count: 0 });
    }
}
