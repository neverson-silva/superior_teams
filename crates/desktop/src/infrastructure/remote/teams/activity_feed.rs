use url::Url;

use crate::application::activity_badge::{
    ACTIVITY_FEED_CONVERSATION_ID, ActivityBadgeItem, ActivityFeedSnapshot,
    parse_activity_horizons, parse_activity_messages_page,
};
use crate::errors::AppError;

use super::{CHAT_SERVICE_ROOT, StartupData};

const ACTIVITY_PAGE_SIZE: usize = 200;
const ACTIVITY_MAX_PAGES: usize = 3;

/// Normalizes an optional region-specific ChatSvc root (`regionGtms.chatService`
/// from `AuthzRegionCache`) into the `/v1/users/ME/conversations` root.
pub(crate) fn chat_service_conversations_root(chat_service_url: Option<&str>) -> String {
    let Some(raw) = chat_service_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return CHAT_SERVICE_ROOT.to_owned();
    };
    let trimmed = raw.trim_end_matches('/');
    if trimmed.ends_with("/v1/users/ME/conversations") {
        return trimmed.to_owned();
    }
    if trimmed.ends_with("/v1/users/ME") {
        return format!("{trimmed}/conversations");
    }
    if trimmed.ends_with("/v1") {
        return format!("{trimmed}/users/ME/conversations");
    }
    if let Ok(parsed) = Url::parse(trimmed)
        && matches!(parsed.scheme(), "https" | "http")
    {
        return format!("{trimmed}/v1/users/ME/conversations");
    }
    CHAT_SERVICE_ROOT.to_owned()
}

pub(crate) fn activity_conversation_url(chat_service_url: Option<&str>) -> String {
    let root = chat_service_conversations_root(chat_service_url);
    format!(
        "{}/{}",
        root.trim_end_matches('/'),
        url::form_urlencoded::byte_serialize(ACTIVITY_FEED_CONVERSATION_ID.as_bytes())
            .collect::<String>(),
    )
}

pub(crate) fn activity_messages_first_page_url(conversation_url: &str) -> String {
    let mut url = Url::parse(&format!("{conversation_url}/messages"))
        .expect("activity conversation url must be valid");
    url.query_pairs_mut()
        .append_pair("view", "msnp24Equivalent|supportsMessageProperties")
        .append_pair("pageSize", &ACTIVITY_PAGE_SIZE.to_string())
        .append_pair("startTime", "1");
    url.into()
}

fn validate_backward_link(raw_link: &str, conversation_url: &str) -> Option<String> {
    let trimmed = raw_link.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    let expected = Url::parse(conversation_url).ok()?;
    if parsed.scheme() != "https" || parsed.host_str() != expected.host_str() {
        return None;
    }
    Some(parsed.into())
}

fn page_reached_horizon_cutoff(
    page_items: &[ActivityBadgeItem],
    seen_ms: i64,
    bookmark_ms: i64,
) -> bool {
    if seen_ms <= 0 && bookmark_ms <= 0 {
        return false;
    }
    let Some(oldest) = page_items.iter().min_by_key(|item| item.timestamp_ms) else {
        return true;
    };
    oldest.timestamp_ms <= seen_ms && oldest.version_ms <= bookmark_ms
}

impl StartupData {
    /// Synchronizes Microsoft Teams' `48:notifications` conversation metadata
    /// (`consumptionhorizon`, `consumptionHorizonBookmark`) and recent unread
    /// activity feed items using zero polling.
    pub async fn sync_activity_feed(
        &self,
        chat_service_url: Option<&str>,
    ) -> Result<ActivityFeedSnapshot, AppError> {
        let conversation_url = activity_conversation_url(chat_service_url);
        let first_messages_url = activity_messages_first_page_url(&conversation_url);

        let (conv_result, page1_result) = tokio::join!(
            self.get_chat_service_json(&conversation_url, "activity_conversation"),
            self.get_chat_service_json(&first_messages_url, "activity_messages"),
        );

        let conv_json = conv_result?;
        let page1_json = page1_result?;
        let horizons = parse_activity_horizons(&conv_json);

        let mut items = parse_activity_messages_page(&page1_json).unwrap_or_default();
        let mut next_link = page1_json
            .pointer("/_metadata/backwardLink")
            .and_then(|value| value.as_str())
            .and_then(|link| validate_backward_link(link, &conversation_url));

        let mut pages_loaded = 1usize;
        let mut cutoff_reached =
            page_reached_horizon_cutoff(&items, horizons.seen_ms, horizons.bookmark_ms);
        while pages_loaded < ACTIVITY_MAX_PAGES
            && !cutoff_reached
            && let Some(link) = next_link.take()
        {
            let Ok(page_json) = self
                .get_chat_service_json(&link, "activity_messages_page")
                .await
            else {
                break;
            };
            pages_loaded += 1;
            let page_items = parse_activity_messages_page(&page_json).unwrap_or_default();
            cutoff_reached =
                page_reached_horizon_cutoff(&page_items, horizons.seen_ms, horizons.bookmark_ms);
            next_link = page_json
                .pointer("/_metadata/backwardLink")
                .and_then(|value| value.as_str())
                .and_then(|value| validate_backward_link(value, &conversation_url));
            items.extend(page_items);
        }

        let mut snapshot = ActivityFeedSnapshot::default();
        snapshot.replace_from_remote(items, horizons);
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::activity_badge::ActivityHorizons;

    #[test]
    fn builds_regional_and_default_activity_urls() {
        assert_eq!(
            activity_conversation_url(None),
            "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations/48%3Anotifications"
        );
        assert_eq!(
            activity_conversation_url(Some("https://teams.cloud.microsoft/api/chatsvc/amer")),
            "https://teams.cloud.microsoft/api/chatsvc/amer/v1/users/ME/conversations/48%3Anotifications"
        );
        assert_eq!(
            activity_conversation_url(Some(
                "https://teams.cloud.microsoft/api/chatsvc/apac/v1/users/ME/conversations/"
            )),
            "https://teams.cloud.microsoft/api/chatsvc/apac/v1/users/ME/conversations/48%3Anotifications"
        );
    }

    #[test]
    fn validates_backward_links_against_same_chatsvc_host() {
        let conv = "https://teams.cloud.microsoft/api/chatsvc/amer/v1/users/ME/conversations/48%3Anotifications";
        assert!(
            validate_backward_link(
                "https://teams.cloud.microsoft/api/chatsvc/amer/v1/users/ME/conversations/48%3Anotifications/messages?backward=1",
                conv,
            )
            .is_some()
        );
        assert!(validate_backward_link("https://evil.example.com/steal", conv).is_none());
        assert!(validate_backward_link("http://teams.cloud.microsoft/insecure", conv).is_none());
    }

    #[test]
    fn horizon_cutoff_stops_early_when_page_oldest_is_covered() {
        let horizons = ActivityHorizons {
            seen_ms: 5000,
            bookmark_ms: 5000,
        };
        let covered = vec![ActivityBadgeItem {
            message_id: "1".into(),
            timestamp_ms: 4000,
            version_ms: 4500,
            read_flag: false,
            ..ActivityBadgeItem::default()
        }];
        assert!(page_reached_horizon_cutoff(
            &covered,
            horizons.seen_ms,
            horizons.bookmark_ms
        ));

        let still_unread = vec![ActivityBadgeItem {
            message_id: "2".into(),
            timestamp_ms: 6000,
            version_ms: 6000,
            read_flag: false,
            ..ActivityBadgeItem::default()
        }];
        assert!(!page_reached_horizon_cutoff(
            &still_unread,
            horizons.seen_ms,
            horizons.bookmark_ms
        ));
    }
}
