use super::*;
use super::{
    chat_sections::validate_chat_section_change, message_media::resolve_message_image_url,
};
use crate::domain::message_content::MessageBlock;

fn section_snapshot() -> Value {
    json!({
        "folderHierarchyVersion": 42,
        "conversationFolderOrder": ["fav", "custom-a", "custom-b", "recent"],
        "conversationFolders": [
            {"id":"fav", "name":"Favorites", "folderType":"Favorites", "conversationFolderItems":[{"conversationId":"chat-1"}]},
            {"id":"custom-a", "name":"Alpha", "folderType":"UserCreated", "conversationFolderItems":[{"conversationId":"chat-2"}]},
            {"id":"custom-b", "name":"Beta", "folderType":"UserCreated", "conversationFolderItems":[{"conversationId":"chat-3"}]},
            {"id":"recent", "folderType":"RecentChats", "conversationFolderItems":[]}
        ]
    })
}

#[test]
fn chat_section_mutations_match_the_csa_folder_contract() {
    let snapshot = section_snapshot();
    let create = plan_chat_section_change(
        &snapshot,
        &SectionChange::Create {
            name: "Roadmap".into(),
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(create.method, reqwest::Method::POST);
    assert_eq!(create.body["folderHierarchyVersion"], 42);
    assert_eq!(create.body["folderName"], "Roadmap");
    assert_eq!(create.body["actions"][0]["action"], "AddFolder");

    let move_section = plan_chat_section_change(
        &snapshot,
        &SectionChange::MoveSection {
            section_id: "custom-a".into(),
            target_id: "custom-b".into(),
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        move_section.body["actions"][0]["newFoldersOrder"],
        json!(["fav", "custom-b", "custom-a", "recent"])
    );

    let move_chat = plan_chat_section_change(
        &snapshot,
        &SectionChange::MoveChat {
            chat_id: "chat-1".into(),
            section_id: Some("custom-b".into()),
            anchor: Some(crate::domain::chat_section::ChatAnchor {
                chat_id: "chat-3".into(),
                after: false,
            }),
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        move_chat.body["actions"],
        json!([
            {"action":"AddItem", "folderId":"custom-b", "itemId":"chat-1", "itemIndex":0},
            {"action":"RemoveItem", "folderId":"fav", "itemId":"chat-1"}
        ])
    );
}

#[test]
fn chat_section_mutations_validate_names_and_protect_system_folders() {
    let mut invalid = SectionChange::Create { name: "\n".into() };
    assert_eq!(
        validate_chat_section_change(&mut invalid).unwrap_err().code,
        "section_name_invalid"
    );
    let error = plan_chat_section_change(
        &section_snapshot(),
        &SectionChange::Delete {
            section_id: "fav".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "teams_sections_system");
}

#[test]
fn chat_service_retry_delay_uses_retry_after_and_bounds_wait() {
    assert_eq!(
        chat_service_retry_delay(Some("0")),
        std::time::Duration::from_secs(1)
    );
    assert_eq!(
        chat_service_retry_delay(Some("12")),
        std::time::Duration::from_secs(12)
    );
    assert_eq!(
        chat_service_retry_delay(Some("120")),
        CHAT_SERVICE_MAX_RETRY
    );
    assert_eq!(
        chat_service_retry_delay(Some("invalid")),
        CHAT_SERVICE_DEFAULT_RETRY
    );
    assert_eq!(chat_service_retry_delay(None), CHAT_SERVICE_DEFAULT_RETRY);
}

#[test]
fn outgoing_image_mime_is_detected_from_file_signatures() {
    assert_eq!(
        outgoing_image_content_type(b"\x89PNG\r\n\x1a\nrest"),
        Some("image/png")
    );
    assert_eq!(
        outgoing_image_content_type(b"\xff\xd8\xffrest"),
        Some("image/jpeg")
    );
    assert_eq!(
        outgoing_image_content_type(b"GIF89arest"),
        Some("image/gif")
    );
    assert_eq!(
        outgoing_image_content_type(b"RIFF0000WEBPrest"),
        Some("image/webp")
    );
    assert_eq!(outgoing_image_content_type(b"<svg></svg>"), None);
    assert_eq!(outgoing_image_content_type(b""), None);
}

#[test]
fn renders_outgoing_mentions_with_utf16_offsets_and_graph_contract() {
    let members = vec![ChatMember {
        id: Some("member-1".into()),
        user_id: Some("11111111-1111-4111-8111-111111111111".into()),
        display_name: Some("Ana <Silva>".into()),
        email: Some("ana@example.test".into()),
        roles: vec![],
    }];
    let text = "😀 @Ana <Silva> oi";
    let start = "😀 ".encode_utf16().count();
    let length = "@Ana <Silva>".encode_utf16().count();
    let mut graph_mentions = Vec::new();
    let rendered = render_outgoing_mentions(
        text,
        vec![OutgoingMention {
            start,
            length,
            user_id: "11111111-1111-4111-8111-111111111111".into(),
        }],
        &members,
        &mut graph_mentions,
    )
    .expect("valid member mention renders");

    assert_eq!(rendered, "😀 @<at id=\"0\">Ana &lt;Silva&gt;</at> oi");
    assert_eq!(graph_mentions[0]["id"], 0);
    assert_eq!(graph_mentions[0]["mentionText"], "Ana <Silva>");
    assert_eq!(
        graph_mentions[0]["mentioned"]["user"]["id"],
        "11111111-1111-4111-8111-111111111111"
    );
}

#[test]
fn rejects_outgoing_mentions_outside_roster_or_with_stale_text() {
    let members = vec![ChatMember {
        id: Some("member-1".into()),
        user_id: Some("11111111-1111-4111-8111-111111111111".into()),
        display_name: Some("Ana".into()),
        email: None,
        roles: vec![],
    }];
    let make_mention = |user_id: &str| OutgoingMention {
        start: 0,
        length: 4,
        user_id: user_id.into(),
    };
    let mut graph_mentions = Vec::new();
    assert_eq!(
        render_outgoing_mentions(
            "@Ana",
            vec![make_mention("22222222-2222-4222-8222-222222222222")],
            &members,
            &mut graph_mentions,
        )
        .unwrap_err()
        .code,
        "message_mention_member"
    );
    assert_eq!(
        render_outgoing_mentions(
            "@Eve",
            vec![make_mention("11111111-1111-4111-8111-111111111111")],
            &members,
            &mut graph_mentions,
        )
        .unwrap_err()
        .code,
        "message_mention_invalid"
    );
}

#[test]
fn message_image_cache_keys_are_stable_and_account_scoped() {
    let first = message_image_cache_path("account-a", "chat-1", "message-1", "hosted", "opaque/id")
        .unwrap();
    assert_eq!(
        first,
        message_image_cache_path("account-a", "chat-1", "message-1", "hosted", "opaque/id")
            .unwrap()
    );
    assert_ne!(
        first,
        message_image_cache_path("account-b", "chat-1", "message-1", "hosted", "opaque/id")
            .unwrap()
    );
    assert_ne!(
        first,
        message_image_cache_path("account-a", "chat-1", "message-2", "hosted", "opaque/id")
            .unwrap()
    );
    assert!(!first.to_string_lossy().contains("opaque/id"));
}

#[test]
fn message_image_sources_use_their_tauri_transport_and_reject_other_origins() {
    let hosted = resolve_message_image_url("chat/1", "message 1", "hosted", "id/+=")
        .expect("Graph hosted content is valid");
    assert_eq!(hosted.auth, MessageImageAuth::Graph);
    assert!(
        hosted
            .url
            .as_str()
            .contains("/chats/chat%2F1/messages/message+1/")
    );

    let media_url = "https://eu-api.asm.skype.com/v1/objects/id/views/imgo";
    let hosted_id = BASE64.encode(format!("id=x,type=1,url={media_url}"));
    let hosted_media = resolve_message_image_url("chat-1", "message-1", "hosted", &hosted_id)
        .expect("Graph hosted id resolves to its Tauri AMS media URL");
    assert_eq!(hosted_media.auth, MessageImageAuth::Teams);
    assert_eq!(hosted_media.url.as_str(), media_url);
    assert_eq!(
        hosted_media.graph_fallback.as_ref().map(Url::as_str),
        Some(
            format!(
                "{GRAPH_ROOT}/chats/chat-1/messages/message-1/hostedContents/{hosted_id}/$value"
            )
            .as_str()
        )
    );

    let graph = "https://graph.microsoft.com/v1.0/chats/chat-1/messages/message-1/hostedContents/abc/$value";
    let graph_image = resolve_message_image_url("chat-1", "message-1", "teams", graph)
        .expect("Tauri Graph hosted content is valid");
    assert_eq!(graph_image.auth, MessageImageAuth::Graph);
    assert!(resolve_message_image_url("another-chat", "message-1", "teams", graph).is_err());

    let ams = resolve_message_image_url(
        "chat-1",
        "message-1",
        "teams",
        "https://eu-api.asm.skype.com/v1/objects/id/views/imgt2_anim",
    )
    .expect("AMS media uses the skype_token transport");
    assert_eq!(ams.auth, MessageImageAuth::Teams);

    let cdn = resolve_message_image_url(
        "chat-1",
        "message-1",
        "teams",
        "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/a/b.gif?v=5",
    )
    .expect("Teams CDN images are public");
    assert_eq!(cdn.auth, MessageImageAuth::PublicTeamsCdn);

    for invalid in [
        "https://example.com/v1/objects/id/views/image",
        "https://eu-api.asm.skype.com.evil.test/v1/objects/id/views/image",
        "http://eu-api.asm.skype.com/v1/objects/id/views/image",
        "https://user@eu-api.asm.skype.com/v1/objects/id/views/image",
        "https://statics.teams.cdn.office.net.evil.test/a.gif",
    ] {
        assert!(
            resolve_message_image_url("chat-1", "message-1", "teams", invalid).is_err(),
            "accepted {invalid}"
        );
    }
}

#[test]
fn message_image_mime_is_detected_from_supported_binary_signatures() {
    assert_eq!(
        detected_message_image_type(b"\x89PNG\r\n\x1a\nrest"),
        Some("image/png")
    );
    assert_eq!(
        detected_message_image_type(b"\xff\xd8\xffrest"),
        Some("image/jpeg")
    );
    assert_eq!(
        detected_message_image_type(b"GIF89arest"),
        Some("image/gif")
    );
    assert_eq!(
        detected_message_image_type(b"RIFFxxxxWEBPrest"),
        Some("image/webp")
    );
    assert_eq!(detected_message_image_type(b"<html>"), None);
}

#[test]
fn account_database_names_are_stable_private_and_isolated() {
    let first = account_database_filename("account-one");
    assert_eq!(first, account_database_filename("account-one"));
    assert_ne!(first, account_database_filename("account-two"));
    assert!(!first.contains("account-one"));
    assert!(first.starts_with("account-") && first.ends_with(".db"));
}

#[tokio::test]
async fn account_database_never_opens_the_legacy_tauri_store() {
    let root = std::env::temp_dir().join(format!(
        "superior-qt-account-migration-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let legacy_path = root.join("superior-teams.turso");
    let legacy = Database::open(&legacy_path).await.unwrap();
    legacy
        .save_current_user_id("legacy-account".into())
        .await
        .unwrap();
    drop(legacy);

    let account_database = open_account_database_at(&root, "legacy-account")
        .await
        .unwrap();
    assert_eq!(
        account_database.current_user_id().await.unwrap(),
        None,
        "Qt must start with its own account database instead of reading Tauri's file"
    );
    assert!(
        root.join(account_database_filename("legacy-account"))
            .exists()
    );
    drop(account_database);
    let legacy = Database::open(&legacy_path).await.unwrap();
    assert_eq!(
        legacy.current_user_id().await.unwrap().as_deref(),
        Some("legacy-account")
    );
    drop(legacy);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn catalog_error_preserves_cache_and_only_warns_when_empty() {
    let (items, warning) = catalog_fallback(Vec::new(), "Graph 403".into());
    assert!(items.is_empty());
    assert_eq!(warning.as_deref(), Some("Graph 403"));

    let cached = Conversation {
        id: "chat-cached".into(),
        title: "Cached conversation".into(),
        preview: String::new(),
        last_message_at: None,
        effective_activity_at: None,
        catalog_order: Some(0),
        is_active_meeting: None,
        chat_type: "group".into(),
        is_unread: None,
        avatar_members: Vec::new(),
        has_custom_avatar: false,
        avatar_photo_ref: None,
        activity_moves_chat: None,
    };
    let (items, warning) = catalog_fallback(vec![cached], "Graph 403".into());
    assert_eq!(items[0].id, "chat-cached");
    assert!(warning.is_none());
}

#[test]
fn empty_chat_service_catalog_surfaces_graph_failure_for_cache_fallback() {
    let empty_page = || RemoteChatPage {
        conversations: Vec::new(),
        next_link: None,
        display_user_id: None,
    };

    let graph_error = AppError::new("graph_forbidden", "Graph 403");
    let result = resolve_empty_chat_service_page(empty_page(), Err(graph_error));
    assert_eq!(result.unwrap_err().code, "graph_forbidden");

    let result = resolve_empty_chat_service_page(empty_page(), Ok(empty_page()))
        .expect("an empty result from both sources is a valid empty catalog");
    assert!(result.conversations.is_empty());
}

#[test]
fn startup_selection_prefers_saved_chat_and_falls_back_to_first() {
    let conversation = |id: &str| Conversation {
        id: id.into(),
        title: format!("Chat {id}"),
        preview: String::new(),
        last_message_at: None,
        effective_activity_at: None,
        catalog_order: None,
        is_active_meeting: None,
        chat_type: "group".into(),
        is_unread: None,
        avatar_members: Vec::new(),
        has_custom_avatar: false,
        avatar_photo_ref: None,
        activity_moves_chat: None,
    };
    let chats = vec![conversation("first"), conversation("saved")];
    assert_eq!(
        choose_startup_chat_id(&chats, Some("saved")).as_deref(),
        Some("saved")
    );
    assert_eq!(
        choose_startup_chat_id(&chats, Some("not-cached")).as_deref(),
        Some("first")
    );
    assert_eq!(choose_startup_chat_id(&[], Some("not-cached")), None);
}

#[test]
fn graph_cursors_require_https_expected_host_and_collection() {
    assert!(
        validate_graph_cursor(
            "https://graph.microsoft.com/v1.0/me/chats?$skiptoken=next",
            "/me/chats"
        )
        .is_ok()
    );
    assert!(
        validate_graph_cursor(
            "https://attacker.example/v1.0/me/chats?$skiptoken=next",
            "/me/chats"
        )
        .is_err()
    );
    assert!(
        validate_graph_cursor(
            "http://graph.microsoft.com/v1.0/me/chats?$skiptoken=next",
            "/me/chats"
        )
        .is_err()
    );
    assert!(
        validate_graph_cursor(
            "https://graph.microsoft.com/v1.0/chats/other/messages?$skiptoken=next",
            "/chats/chat-id/messages"
        )
        .is_err()
    );
    assert!(
        validate_graph_cursor(
            "https://graph.microsoft.com/v1.0/chats/chat-id/members?$skiptoken=next",
            "/chats/chat-id/members"
        )
        .is_ok()
    );
    assert!(
        validate_graph_cursor(
            "https://graph.microsoft.com/v1.0/chats/other/members?$skiptoken=next",
            "/chats/chat-id/members"
        )
        .is_err()
    );
}

#[test]
fn graph_chat_member_payload_keeps_identity_and_owner_role() {
    let member: GraphChatMember = serde_json::from_value(json!({
        "id": "membership-id",
        "userId": "user-id",
        "displayName": "Pessoa Real",
        "email": "pessoa@example.test",
        "roles": ["owner"]
    }))
    .unwrap();
    assert_eq!(member.id.as_deref(), Some("membership-id"));
    assert_eq!(member.user_id.as_deref(), Some("user-id"));
    assert_eq!(member.display_name.as_deref(), Some("Pessoa Real"));
    assert_eq!(member.email.as_deref(), Some("pessoa@example.test"));
    assert_eq!(member.roles, ["owner"]);
}

#[test]
fn chat_service_cursors_are_bound_to_expected_routes() {
    let catalog_cursor =
        format!("{CHAT_SERVICE_ROOT}?view=msnp24Equivalent&pageSize=50&cursor=next");
    assert!(normalize_chat_service_url(&catalog_cursor, CHAT_SERVICE_ROOT).is_ok());
    assert!(
        normalize_chat_service_url(
            "https://example.invalid/api/chatsvc/emea/v1/users/ME/conversations?cursor=next",
            CHAT_SERVICE_ROOT
        )
        .is_err()
    );

    let route = chat_service_messages_route("19:chat-id@thread.v2").unwrap();
    assert!(normalize_chat_service_url(&route, &route).is_ok());
    let other_route = chat_service_messages_route("19:other-chat@thread.v2").unwrap();
    assert!(normalize_chat_service_url(&other_route, &route).is_err());
}

#[test]
fn chat_service_display_identity_uses_catalog_pair_intersection() {
    let me = "8f6f31a2-289d-41cb-8e57-8ef149f26811";
    let peer_a = "fe1a6a60-8973-4c18-8933-4d933c05b264";
    let peer_b = "9d7e61c7-9242-4cd3-b6ec-a59cbe970728";
    let graph_id = "0f56875c-8bd1-4948-ad9e-58018919a739";
    let ids = [
        format!("19:{me}_{peer_a}@unq.gbl.spaces"),
        format!("19:{me}_{peer_b}@unq.gbl.spaces"),
    ];

    let display_user = display_user_from_chats(ids.iter().map(String::as_str));
    assert_eq!(display_user.as_deref(), Some(me));

    let first_pair = ids[0].as_str();
    let conversation = json!({
        "id": first_pair,
        "members": [
            {"userId": format!("8:orgid:{me}"), "displayName": "Usuário autenticado"},
            {"userId": format!("8:orgid:{peer_a}"), "displayName": "Jonathan Camargo Fonseca"}
        ],
        "lastMessage": {
            "from": format!("8:orgid/{me}"),
            "imdisplayname": "Usuário autenticado",
            "content": "<p>Mensagem enviada</p>"
        }
    });

    // Passing the Graph /me identifier into ChatSvc misidentifies the first
    // roster member (the signed-in user) as the one-to-one peer.
    let incorrectly_mapped = map_chat_service_conversation(&conversation, graph_id, 0).unwrap();
    assert_eq!(incorrectly_mapped.title, "Usuário autenticado");

    // The Tauri contract derives the ChatSvc identity from the catalog's ID
    // pairs and produces the peer identity, title and avatar participant.
    let mapped =
        map_chat_service_conversation(&conversation, display_user.as_deref().unwrap(), 0).unwrap();
    assert_eq!(mapped.title, "Jonathan Camargo Fonseca");
    assert_eq!(mapped.avatar_members.len(), 1);
    assert_eq!(mapped.avatar_members[0].user_id, peer_a);
}

#[test]
fn chat_service_display_identity_rejects_ambiguous_catalog_pairs() {
    let one_chat = "19:8f6f31a2-289d-41cb-8e57-8ef149f26811_fe1a6a60-8973-4c18-8933-4d933c05b264@unq.gbl.spaces";
    assert_eq!(display_user_from_chats([one_chat].into_iter()), None);

    let self_chat = "19:8f6f31a2-289d-41cb-8e57-8ef149f26811_8f6f31a2-289d-41cb-8e57-8ef149f26811@unq.gbl.spaces";
    assert_eq!(
        display_user_from_chats([self_chat].into_iter()).as_deref(),
        Some("8f6f31a2-289d-41cb-8e57-8ef149f26811")
    );
}

#[test]
fn maps_chat_service_conversations_and_messages_into_qml_models() {
    let current_user = "current-user";
    let conversation = json!({
        "id": "19:group@thread.v2",
        "threadProperties": {"productThreadType": "Chat", "topic": "Equipe"},
        "members": [
            {"userId": "8:orgid:current-user", "displayName": "Eu"},
            {"userId": "8:orgid:peer-user", "displayName": "Pessoa"}
        ],
        "lastMessage": {
            "id": "1796660629128",
            "from": "8:orgid/peer-user",
            "imdisplayname": "Pessoa",
            "content": "<p>Mensagem recente</p>",
            "originalarrivaltime": "2026-12-07T12:00:00Z"
        }
    });
    let mapped = map_chat_service_conversation(&conversation, current_user, 2).unwrap();
    assert_eq!(mapped.id, "19:group@thread.v2");
    assert_eq!(mapped.title, "Equipe");
    assert_eq!(mapped.preview, "Mensagem recente");
    assert_eq!(mapped.catalog_order, Some(2));
    assert_eq!(mapped.avatar_members[0].user_id, "peer-user");

    let message = json!({
        "id": "1796660629128",
        "from": "8:orgid/peer-user",
        "imdisplayname": "Pessoa",
        "messagetype": "RichText/Html",
        "content": "<p>Mensagem <b>real</b> <a href=\"https://example.com/teams\">site</a></p>",
        "originalarrivaltime": "2026-12-07T12:00:00Z"
    });
    let mapped = map_chat_service_message("19:group@thread.v2", current_user, &message).unwrap();
    assert_eq!(mapped.body, "Mensagem real site");
    assert!(!mapped.is_mine);
    assert_eq!(mapped.sender_name, "Pessoa");
    assert!(mapped.content.blocks.iter().any(|block| matches!(
        block,
        MessageBlock::Link { text, url }
            if text == "site" && url == "https://example.com/teams"
    )));
}

#[test]
fn serializes_real_chat_profile_ids_and_cached_photo_data() {
    let peer = "5e4c6338-00af-4ad6-a8a3-34513dcd2fd3";
    let conversation = Conversation {
        id: "direct-chat".into(),
        title: "Pessoa Real".into(),
        preview: "Mensagem real".into(),
        last_message_at: None,
        effective_activity_at: None,
        catalog_order: None,
        is_active_meeting: None,
        chat_type: "oneOnOne".into(),
        is_unread: Some(false),
        avatar_members: vec![ConversationParticipant {
            user_id: peer.to_owned(),
            display_name: Some("Pessoa Real".into()),
        }],
        has_custom_avatar: false,
        avatar_photo_ref: None,
        activity_moves_chat: None,
    };
    let rows: Value =
        serde_json::from_str(&conversations_json(std::slice::from_ref(&conversation))).unwrap();
    assert_eq!(rows[0]["profileId"], peer);

    let photos = HashMap::from([(peer.to_owned(), Some("data:image/png;base64,AA==".into()))]);
    let profiles: Value =
        serde_json::from_str(&chat_profiles_json(&[conversation], &photos)).unwrap();
    assert_eq!(profiles[peer]["displayName"], "Pessoa Real");
    assert_eq!(profiles[peer]["photo"], "data:image/png;base64,AA==");
}

#[test]
fn account_photo_hydration_includes_the_signed_in_user_and_profile_photo() {
    let current_user_id = "ffffffff-ffff-ffff-ffff-ffffffffffff";
    let conversations = (0..16)
        .map(|group| Conversation {
            id: format!("large-group-{group}"),
            title: "Grupo grande".into(),
            preview: String::new(),
            last_message_at: None,
            effective_activity_at: None,
            catalog_order: None,
            is_active_meeting: None,
            chat_type: "group".into(),
            is_unread: Some(false),
            avatar_members: (group * 4..group * 4 + 4)
                .map(|index| ConversationParticipant {
                    user_id: format!("00000000-0000-0000-0000-{index:012x}"),
                    display_name: Some(format!("Membro {index}")),
                })
                .collect(),
            has_custom_avatar: false,
            avatar_photo_ref: None,
            activity_moves_chat: None,
        })
        .collect::<Vec<_>>();

    let ids = chat_avatar_ids_with_current_user(
        &conversations,
        Some("8:ORGID:FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF"),
    );
    assert_eq!(ids.len(), 64);
    assert!(ids.contains(&current_user_id.to_owned()));

    let photo = "data:image/png;base64,AA==";
    let photos = HashMap::from([(current_user_id.to_owned(), Some(photo.to_owned()))]);
    let profile = CurrentUserProfile {
        id: current_user_id.to_owned(),
        display_name: Some("Neverson Bento da Silva".into()),
        mail: None,
        user_principal_name: None,
    };
    let profiles: Value = serde_json::from_str(&chat_profiles_json_with_current_user(
        &conversations,
        &photos,
        Some(&profile),
    ))
    .unwrap();
    assert_eq!(
        profiles[current_user_id]["displayName"],
        "Neverson Bento da Silva"
    );
    assert_eq!(profiles[current_user_id]["photo"], photo);
}

#[test]
fn current_account_photo_uses_the_me_photo_endpoint() {
    let url = graph_current_user_photo_url().unwrap();
    assert_eq!(
        url.as_str(),
        "https://graph.microsoft.com/v1.0/me/photo/$value"
    );
}

#[test]
fn presence_updates_use_qml_states_and_preserve_oof_information() {
    let updates: Value = serde_json::from_str(&presence_updates_json(&[
        crate::infrastructure::local::database::CachedPresence {
            user_id: "8:orgid:5e4c6338-00af-4ad6-a8a3-34513dcd2fd3".into(),
            availability: "DoNotDisturb".into(),
            activity: Some("DoNotDisturb".into()),
            out_of_office: true,
            observed_at: 42,
        },
    ]))
    .unwrap();
    assert_eq!(
        updates["5e4c6338-00af-4ad6-a8a3-34513dcd2fd3"]["presence"],
        "out-of-office"
    );
    assert_eq!(
        updates["5e4c6338-00af-4ad6-a8a3-34513dcd2fd3"]["presenceActivity"],
        "DoNotDisturb"
    );
    assert_eq!(
        updates["5e4c6338-00af-4ad6-a8a3-34513dcd2fd3"]["presenceObservedAt"],
        42
    );
}

#[test]
fn maps_graph_catalog_entry_and_serializes_ui_roles() {
    let chat = GraphChat {
        id: "chat-42".into(),
        chat_type: "oneOnOne".into(),
        topic: None,
        members: vec![
            GraphMember {
                id: Some("self-id".into()),
                user_id: Some("self-id".into()),
                display_name: Some("Current User".into()),
            },
            GraphMember {
                id: Some("peer-id".into()),
                user_id: Some("peer-id".into()),
                display_name: Some("Peer Name".into()),
            },
        ],
        last_message_preview: Some(GraphPreview {
            created_date_time: Some("2026-12-07T12:30:00Z".into()),
            is_deleted: Some(false),
            message_type: Some("message".into()),
            body: Some(GraphBody {
                content: Some("<p>Hello &amp; welcome</p>".into()),
                content_type: Some("html".into()),
            }),
            from: Some(GraphFrom {
                user: Some(GraphUser {
                    id: Some("peer-id".into()),
                    display_name: Some("Peer Name".into()),
                }),
            }),
        }),
        viewpoint: Some(GraphViewpoint {
            last_message_read_date_time: Some("2026-12-07T12:00:00Z".into()),
        }),
    };

    let conversation = chat.into_domain("self-id", 0);
    assert_eq!(conversation.title, "Peer Name");
    assert_eq!(conversation.preview, "Hello & welcome");
    assert_eq!(conversation.is_unread, Some(true));
    assert_eq!(conversation.avatar_members.len(), 1);
    let value: Value = serde_json::from_str(&conversations_json(&[conversation])).unwrap();
    assert_eq!(value[0]["chatId"], "chat-42");
    let members: Value = serde_json::from_str(
        value[0]["membersJson"]
            .as_str()
            .expect("QML member payload is serialized JSON"),
    )
    .expect("parse QML member payload");
    assert_eq!(members[0]["displayName"], "Peer Name");
}

#[test]
fn graph_chat_unread_state_matches_tauri_read_horizon_rules() {
    let chat: GraphChat = serde_json::from_value(json!({
        "id": "chat-1",
        "chatType": "oneOnOne",
        "lastMessagePreview": {
            "createdDateTime": "2026-12-07T12:00:00Z",
            "messageType": "message",
            "from": {"user": {"id": "peer-user"}}
        },
        "viewpoint": {"lastMessageReadDateTime": "2026-12-07T11:59:00Z"}
    }))
    .unwrap();
    assert_eq!(chat.unread_state("current-user"), Some(true));

    let read_chat: GraphChat = serde_json::from_value(json!({
        "id": "chat-2",
        "chatType": "oneOnOne",
        "lastMessagePreview": {
            "createdDateTime": "2026-12-07T12:00:00Z",
            "messageType": "message",
            "from": {"user": {"id": "peer-user"}}
        },
        "viewpoint": {"lastMessageReadDateTime": "2026-12-07T12:01:00Z"}
    }))
    .unwrap();
    assert_eq!(read_chat.unread_state("current-user"), Some(false));

    let system_event: GraphChat = serde_json::from_value(json!({
        "id": "chat-3",
        "chatType": "oneOnOne",
        "lastMessagePreview": {
            "createdDateTime": "2026-12-07T12:00:00Z",
            "messageType": "systemEvent",
            "from": {"user": {"id": "peer-user"}}
        }
    }))
    .unwrap();
    assert_eq!(system_event.unread_state("current-user"), Some(false));

    let incoming_without_horizon: GraphChat = serde_json::from_value(json!({
        "id": "chat-4",
        "chatType": "oneOnOne",
        "lastMessagePreview": {
            "createdDateTime": "2026-12-07T12:00:00Z",
            "messageType": "message",
            "from": {"user": {"id": "peer-user"}}
        }
    }))
    .unwrap();
    assert_eq!(
        incoming_without_horizon.unread_state("current-user"),
        Some(true)
    );
}

#[test]
fn maps_graph_message_to_the_existing_qml_row_contract() {
    let message = GraphMessage {
        id: "message-7".into(),
        created_date_time: Some("2026-12-07T12:31:00Z".into()),
        last_modified_date_time: None,
        deleted_date_time: None,
        from: Some(GraphFrom {
            user: Some(GraphUser {
                id: Some("peer-id".into()),
                display_name: Some("Peer Name".into()),
            }),
        }),
        body: Some(GraphBody {
            content: Some("<p>Actual <a href=\"https://example.com/graph\">message</a></p>".into()),
            content_type: Some("html".into()),
        }),
        message_type: Some("message".into()),
        importance: None,
        attachments: None,
        mentions: None,
        reactions: vec![],
    };

    let mapped = message.into_domain("chat-42", "self-id");
    assert_eq!(mapped.body, "Actual message");
    assert!(!mapped.is_mine);
    assert!(mapped.content.blocks.iter().any(|block| matches!(
        block,
        MessageBlock::Link { text, url }
            if text == "message" && url == "https://example.com/graph"
    )));
    let value: Value = serde_json::from_str(&messages_json(&[mapped])).unwrap();
    assert_eq!(value[0]["messageId"], "message-7");
    assert_eq!(value[0]["createdAt"], "2026-12-07T12:31:00Z");
    assert_eq!(value[0]["author"], "Peer Name");
    assert_eq!(value[0]["body"], "Actual message");
}

#[test]
fn chat_file_upload_url_encodes_names_without_changing_the_teams_folder() {
    let url = chat_file_upload_session_url("relatório final #1.pdf").unwrap();
    assert!(url.starts_with(
        "https://graph.microsoft.com/v1.0/me/drive/root:/Microsoft%20Teams%20Chat%20Files/"
    ));
    assert!(url.ends_with(":/createUploadSession"));
    assert!(url.contains("relat%C3%B3rio%20final%20%231.pdf"));
}

#[test]
fn chat_file_metadata_matches_the_teams_chat_service_contract() {
    let file = UploadedChatFile {
        name: "Roadmap.PDF".into(),
        web_url: "https://tenant.sharepoint.com/personal/user/Documents/Roadmap.PDF".into(),
        content_url: "https://tenant.sharepoint.com/personal/user/Documents/Roadmap.PDF".into(),
        attachment_id: "01234567-89ab-cdef-0123-456789abcdef".into(),
        drive_id: "drive-id".into(),
        item_id: "item-id".into(),
    };
    let properties = teams_file_properties(std::slice::from_ref(&file));
    assert_eq!(properties[0]["@type"], "http://schema.skype.com/File");
    assert_eq!(properties[0]["fileType"], "pdf");
    assert_eq!(
        properties[0]["baseUrl"],
        "https://tenant.sharepoint.com/personal/user/"
    );
    let attachments = teams_file_attachments(&[file]);
    assert_eq!(attachments[0]["contentType"], "reference");
    assert_eq!(attachments[0]["name"], "Roadmap.PDF");
}

#[test]
fn upload_urls_reject_plain_http_and_urls_with_credentials() {
    assert!(validate_upload_url("http://upload.example/token").is_err());
    assert!(validate_upload_url("https://user:password@upload.example/token").is_err());
    assert_eq!(
        validate_upload_url("https://upload.example/token").unwrap(),
        "https://upload.example/token"
    );
}

#[test]
fn graph_etag_exposes_only_a_braced_guid() {
    assert_eq!(
        etag_guid("{01234567-89ab-cdef-0123-456789abcdef},4"),
        Some("01234567-89ab-cdef-0123-456789abcdef".into())
    );
    assert_eq!(etag_guid("not-a-guid"), None);
}
