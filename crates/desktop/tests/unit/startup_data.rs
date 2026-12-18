use super::*;

fn temporary_database_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("superior-gpui-avatar-{}.db", uuid::Uuid::new_v4()))
}

#[test]
fn chat_presence_ids_cover_users_beyond_the_photo_hydration_cap() {
    let conversations = (1..=80u128)
        .map(|index| crate::domain::message::Conversation {
            id: format!("19:group-{index}@thread.v2"),
            title: String::new(),
            preview: String::new(),
            last_message_at: None,
            last_read_at: None,
            is_mentioned: false,
            effective_activity_at: None,
            catalog_order: None,
            is_active_meeting: None,
            chat_type: "group".into(),
            is_unread: None,
            muted: false,
            muted_known: false,
            avatar_members: vec![crate::domain::message::ConversationParticipant {
                user_id: format!("8:orgid:{}", uuid::Uuid::from_u128(index).hyphenated()),
                display_name: None,
            }],
            has_custom_avatar: false,
            avatar_photo_metadata_known: false,
            avatar_photo_ref: None,
            provider_hidden: None,
            activity_moves_chat: None,
            suppress_latest_activity_preview: false,
        })
        .collect::<Vec<_>>();
    let current_user_id = uuid::Uuid::from_u128(1000).to_string();

    let photo_ids = chat_avatar_ids(&conversations);
    let presence_ids = chat_presence_ids_with_current_user(&conversations, Some(&current_user_id));

    assert_eq!(photo_ids.len(), 64);
    assert_eq!(presence_ids.len(), 81);
    assert!(presence_ids.contains(&current_user_id));
}

#[test]
fn chat_service_catalog_cursor_accepts_the_current_users_collection_route() {
    let expected = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations";
    let cursor = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/chat-user-id/conversations?cursor=opaque";

    let normalized = normalize_chat_service_catalog_url(cursor, expected)
        .expect("Teams conversation collection cursor is valid");
    assert_eq!(normalized, cursor);
    assert_eq!(
        chat_service_catalog_cursor_rejection_reason(cursor, expected),
        "accepted"
    );
}

#[test]
fn chat_service_catalog_cursor_rejects_untrusted_origin_and_unrelated_route() {
    let expected = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations";
    let untrusted = "https://teams.microsoft.com.attacker.invalid/api/csa/emea/api/v1/teams/users/me/conversations?cursor=opaque";
    let unrelated =
        "https://teams.cloud.microsoft/api/csa/emea/api/v1/teams/users/me/messages?cursor=opaque";

    assert!(normalize_chat_service_catalog_url(untrusted, expected).is_err());
    assert_eq!(
        chat_service_catalog_cursor_rejection_reason(untrusted, expected),
        "origin_mismatch"
    );
    assert!(normalize_chat_service_catalog_url(unrelated, expected).is_err());
    assert_eq!(
        chat_service_catalog_cursor_rejection_reason(unrelated, expected),
        "conversation_route_missing"
    );
}

#[test]
fn chat_service_catalog_cursor_accepts_an_opaque_service_user_id_only_on_same_route() {
    let expected = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/conversations";
    let cursor = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/service-user-opaque/conversations?cursor=opaque";

    assert_eq!(
        normalize_chat_service_catalog_url(cursor, expected).unwrap(),
        cursor
    );
    assert_eq!(
        chat_service_catalog_cursor_rejection_reason(cursor, expected),
        "accepted"
    );

    let wrong_collection = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/service-user-opaque/messages?cursor=opaque";
    assert!(normalize_chat_service_catalog_url(wrong_collection, expected).is_err());
    let unsafe_user_segment = "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/user%2Fother/conversations?cursor=opaque";
    assert!(normalize_chat_service_catalog_url(unsafe_user_segment, expected).is_err());
    assert_eq!(
        chat_service_catalog_cursor_rejection_reason(unsafe_user_segment, expected),
        "unsafe_user_segment"
    );
}

#[test]
fn chat_service_self_chat_pair_is_not_mapped_as_an_extra_one_to_one_row() {
    let self_chat = json!({
        "id": "19:alice_alice@unq.gbl.spaces",
        "chatType": "oneOnOne",
        "members": [{"id": "alice", "displayName": "Alice"}]
    });
    assert!(map_chat_service_conversation(&self_chat, "alice", 0).is_none());

    let ordinary_direct_chat = json!({
        "id": "19:alice_bob@unq.gbl.spaces",
        "chatType": "oneOnOne",
        "members": [{"id": "bob", "displayName": "Bob"}]
    });
    assert!(map_chat_service_conversation(&ordinary_direct_chat, "alice", 0).is_some());
}

#[tokio::test]
async fn graph_fallback_preserves_chat_service_custom_avatar_and_does_not_invent_one() {
    let path = temporary_database_path();
    let database = Database::open(&path)
        .await
        .expect("open temporary database");
    let custom_chat_id = "19:custom-group@thread.v2";
    let cached_chat_service = map_chat_service_conversation(
        &json!({
            "id": custom_chat_id,
            "threadProperties": {
                "productThreadType": "Chat",
                "topic": "Roadmap",
                // Synthetic/non-fetchable: this test covers cached reference
                // preservation, not downloading or displaying image pixels.
                "picture": "URL@https://example.invalid/avatar"
            },
            "members": [{"id": "alice", "displayName": "Alice"}]
        }),
        "me",
        0,
    )
    .expect("map ChatSvc group with supported picture reference");
    assert!(cached_chat_service.has_custom_avatar);
    assert_eq!(
        cached_chat_service.avatar_photo_ref.as_deref(),
        Some("URL@https://example.invalid/avatar")
    );

    let graph_custom_chat: GraphChat = serde_json::from_value(json!({
        "id": custom_chat_id,
        "chatType": "group",
        "topic": "Roadmap",
        "members": [{"id": "alice", "displayName": "Alice"}]
    }))
    .expect("deserialize Graph /me/chats group payload");
    let graph_fallback = graph_custom_chat.into_domain("me", 0);
    assert!(!graph_fallback.has_custom_avatar);
    assert!(graph_fallback.avatar_photo_ref.is_none());

    database
        .save_conversations(vec![cached_chat_service, graph_fallback])
        .await
        .expect("save Graph fallback over cached conversation");
    let persisted_custom_chat = database
        .conversation_by_id(custom_chat_id.into())
        .await
        .expect("read cached conversation")
        .expect("cached group exists");
    assert!(persisted_custom_chat.has_custom_avatar);
    assert_eq!(
        persisted_custom_chat.avatar_photo_ref.as_deref(),
        Some("URL@https://example.invalid/avatar")
    );

    let graph_plain_chat: GraphChat = serde_json::from_value(json!({
        "id": "19:plain-group@thread.v2",
        "chatType": "group",
        "topic": "Planning",
        "members": [{"id": "bob", "displayName": "Bob"}]
    }))
    .expect("deserialize Graph group without prior custom avatar state");
    let graph_plain_group = graph_plain_chat.into_domain("me", 1);
    assert!(!graph_plain_group.has_custom_avatar);
    assert!(graph_plain_group.avatar_photo_ref.is_none());
    assert_eq!(graph_plain_group.avatar_members.len(), 1);

    drop(database);
    let _ = std::fs::remove_file(path);
}
