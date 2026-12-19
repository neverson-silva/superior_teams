use super::*;

#[test]
fn only_the_official_echo_bot_can_use_a_direct_thread_call() {
    let thread = "19:thread-guid@thread.v2";
    let join_url = meeting_protocol::echo_test_bot_join_url(thread).unwrap();
    let valid = json!({"_directCallee": meeting_protocol::ECHO_TEST_BOT_MRI});
    let target = resolve_target(Some(&valid), &join_url).unwrap();
    assert_eq!(target.thread_id.as_deref(), Some(thread));
    assert_eq!(
        target.direct_callee.as_deref(),
        Some(meeting_protocol::ECHO_TEST_BOT_MRI)
    );

    let arbitrary = json!({"_directCallee": "8:orgid:any-user"});
    assert!(resolve_target(Some(&arbitrary), &join_url).is_err());
    assert!(resolve_target(Some(&valid), "https://teams.microsoft.com/").is_err());
}

#[test]
fn remote_video_slots_route_roster_sources_through_negotiated_mids() {
    let mut slots = RemoteVideoSlots::default();
    slots.sync(&[("2".into(), 42), ("3".into(), 43)]);
    slots.reconcile(&[(501, "p1".into()), (502, "p2".into())], None);

    assert_eq!(slots.source_for_mid("2"), None);
    assert_eq!(slots.source_for_mid("3"), None);
    let first_request = slots.next_pending().expect("first video request");
    assert_eq!(first_request.mid, "2");
    assert_eq!(first_request.stream_id, 42);
    assert_eq!(first_request.source_id, Some(501));
    slots.finish(&first_request, true);
    let second_request = slots.next_pending().expect("second video request");
    assert_eq!(second_request.mid, "3");
    assert_eq!(second_request.source_id, Some(502));
    slots.finish(&second_request, true);
    assert_eq!(slots.source_for_mid("2"), Some(501));
    assert_eq!(slots.source_for_mid("3"), Some(502));

    slots.reconcile(&[(502, "p2".into()), (503, "p3".into())], None);
    assert_eq!(slots.source_for_mid("2"), Some(501));
    assert_eq!(slots.source_for_mid("3"), Some(502));
    let third_request = slots.next_pending().expect("replacement video request");
    assert_eq!(third_request.mid, "2");
    assert_eq!(third_request.source_id, Some(503));
    slots.finish(&third_request, true);
    assert_eq!(slots.source_for_mid("2"), Some(503));
}

#[test]
fn stale_video_control_result_cannot_mutate_a_renegotiated_slot() {
    let mut slots = RemoteVideoSlots::default();
    slots.sync(&[("2".into(), 42)]);
    slots.reconcile(&[(501, "p1".into())], None);
    let stale_request = slots.next_pending().expect("initial video request");

    slots.sync(&[("4".into(), 44)]);
    slots.reconcile(&[(502, "p2".into())], None);
    slots.finish(&stale_request, true);

    assert_eq!(slots.source_for_mid("4"), None);
    let current_request = slots.next_pending().expect("current video request");
    assert_eq!(current_request.mid, "4");
    assert_eq!(current_request.stream_id, 44);
    assert_eq!(current_request.source_id, Some(502));
    slots.finish(&current_request, true);
    assert_eq!(slots.source_for_mid("4"), Some(502));
}

#[test]
fn video_source_request_uses_source_id_and_negotiated_stream_msid() {
    let request = video_source_request_body("2", 42, Some(501), 7, RemoteVideoDetail::Gallery);
    assert_eq!(
        request["applyChannelParameters"]["multiChannelParameter"]["mids"],
        json!(["2"])
    );
    let media_parameter =
        request["applyChannelParameters"]["multiChannelParameter"]["mediaParameter"]
            .as_str()
            .expect("serialized media parameter");
    let control: Value = serde_json::from_str(media_parameter).unwrap();
    assert_eq!(control["controlVideoStreaming"]["sequenceNumber"], 7);
    assert_eq!(
        control["controlVideoStreaming"]["controlInfo"]["sourceId"],
        501
    );
    assert_eq!(
        control["controlVideoStreaming"]["controlInfo"]["streamMsid"],
        42
    );
}

#[test]
fn speaking_tracker_requires_attack_and_tracks_participants_independently() {
    let start = Instant::now();
    let mut tracker = SpeakingActivityTracker::default();

    for index in 0..SPEAKING_ATTACK_PACKETS {
        let transition = tracker.observe(
            "participant-a",
            true,
            start + Duration::from_millis(u64::from(index) * 20),
        );
        assert_eq!(
            transition,
            (index + 1 == SPEAKING_ATTACK_PACKETS).then_some(true)
        );
    }

    for index in 0..SPEAKING_ATTACK_PACKETS {
        let transition = tracker.observe(
            "participant-b",
            true,
            start + Duration::from_millis(100 + u64::from(index) * 20),
        );
        assert_eq!(
            transition,
            (index + 1 == SPEAKING_ATTACK_PACKETS).then_some(true)
        );
    }

    assert!(tracker.participants["participant-a"].speaking);
    assert!(tracker.participants["participant-b"].speaking);
}

#[test]
fn speaking_tracker_holds_through_short_silence_then_expires() {
    let start = Instant::now();
    let mut tracker = SpeakingActivityTracker::default();
    for index in 0..SPEAKING_ATTACK_PACKETS {
        tracker.observe(
            "participant-a",
            true,
            start + Duration::from_millis(u64::from(index) * 10),
        );
    }

    tracker.observe("participant-a", false, start + Duration::from_millis(100));
    tracker.observe("participant-a", false, start + Duration::from_millis(200));
    assert!(
        tracker
            .expire(start + Duration::from_millis(479))
            .is_empty()
    );
    assert_eq!(
        tracker.expire(start + Duration::from_millis(480)),
        vec![String::from("participant-a")]
    );
}

#[test]
fn speaking_tracker_discards_departed_participant_state() {
    let start = Instant::now();
    let mut tracker = SpeakingActivityTracker::default();
    for index in 0..SPEAKING_ATTACK_PACKETS {
        tracker.observe(
            "participant-a",
            true,
            start + Duration::from_millis(u64::from(index) * 20),
        );
    }
    tracker.observe("participant-b", false, start);

    let available = HashSet::from([String::from("participant-b")]);
    assert_eq!(
        tracker.clear_unavailable(&available),
        vec![String::from("participant-a")]
    );
    assert!(!tracker.participants.contains_key("participant-a"));
    assert!(tracker.participants.contains_key("participant-b"));
}

#[test]
fn muted_and_unknown_roster_states_are_not_treated_as_open() {
    let roster = json!({"participants": {
        "participant-a": {"isMuted": true},
        "participant-b": {"muted": false},
        "participant-c": {}
    }});
    assert_eq!(
        roster_participant_muted(&roster, "PARTICIPANT-A"),
        Some(true)
    );
    assert_eq!(
        roster_participant_muted(&roster, "participant-b"),
        Some(false)
    );
    assert_eq!(roster_participant_muted(&roster, "participant-c"), None);
    assert_eq!(roster_participant_muted(&roster, "missing"), None);
}

#[test]
fn speaking_requires_no_explicit_mute_and_positive_voice_activity() {
    assert!(!remote_voice_activity_allowed(Some(true), Some(true)));
    assert!(remote_voice_activity_allowed(None, Some(true)));
    assert!(!remote_voice_activity_allowed(Some(false), None));
    assert!(!remote_voice_activity_allowed(Some(false), Some(false)));
    assert!(remote_voice_activity_allowed(Some(false), Some(true)));

    assert!(!local_voice_activity_detected(false, Some(true), Some(0.5)));
    assert!(!local_voice_activity_detected(true, None, None));
    assert!(!local_voice_activity_detected(true, None, Some(f32::NAN)));
    assert!(!local_voice_activity_detected(
        true,
        None,
        Some(LOCAL_SPEAKING_RMS_THRESHOLD / 2.0)
    ));
    assert!(local_voice_activity_detected(
        true,
        None,
        Some(LOCAL_SPEAKING_RMS_THRESHOLD)
    ));
    assert!(local_voice_activity_detected(true, Some(true), Some(0.001)));
    assert!(!local_voice_activity_detected(true, Some(false), Some(0.5)));
}

#[test]
fn audio_and_video_sources_map_only_outbound_streams_to_roster_identity() {
    let roster = json!({"participants": {
        "participant-a": {"endpoints": {"endpoint-a": {"call": {"mediaStreams": [
            {"type": "audio", "direction": "sendonly", "sourceId": "101"},
            {"type": "video", "direction": "sendrecv", "sourceId": 102},
            {"type": "audio", "direction": "recvonly", "sourceId": 103},
            {"type": "video", "direction": "inactive", "sourceId": 104}
        ]}}}},
        "participant-b": {"endpoints": {"endpoint-b": {"call": {"mediaStreams": [
            {"type": "audio", "direction": "sendonly", "sourceId": 201},
            {"type": "video", "direction": "sendonly", "sourceId": 202}
        ]}}}}
    }});

    assert_eq!(
        audio_sources_from_roster(&roster)
            .get(&101)
            .map(|source| source.participant_id.as_str()),
        Some("participant-a")
    );
    assert_eq!(
        audio_sources_from_roster(&roster)
            .get(&201)
            .map(|source| source.participant_id.as_str()),
        Some("participant-b")
    );
    assert!(!audio_sources_from_roster(&roster).contains_key(&103));
    assert!(!audio_sources_from_roster(&roster).contains_key(&102));
    assert_eq!(
        video_sources_from_roster(&roster)
            .get(&102)
            .map(String::as_str),
        Some("participant-a")
    );
    assert_eq!(
        video_sources_from_roster(&roster)
            .get(&202)
            .map(String::as_str),
        Some("participant-b")
    );
    assert!(!video_sources_from_roster(&roster).contains_key(&104));
}

#[test]
fn audio_source_mute_and_video_sources_follow_each_roster_endpoint() {
    let roster = json!({"participants": {
        "multi-device": {"endpoints": [
            {"endpointState": {"state": {"isMuted": true}}, "call": {"mediaStreams": [
                {"type": "audio", "direction": "sendonly", "sourceId": "301"},
                {"type": "video", "direction": "sendonly", "sourceId": "401"}
            ]}},
            {"endpointState": {"state": {"isMuted": false}}, "call": {"mediaStreams": [
                {"type": "audio", "direction": "sendrecv", "sourceId": 302},
                {"type": "video", "direction": "sendrecv", "sourceId": 402}
            ]}}
        ]},
        "root-streams": {"isMuted": false, "mediaStreams": [
            {"type": "audio", "direction": "sendonly", "sourceId": 501},
            {"type": "video", "direction": "sendonly", "sourceId": 601}
        ]}
    }});

    let audio_sources = audio_sources_from_roster(&roster);
    assert_eq!(audio_sources[&301].microphone_muted, Some(true));
    assert_eq!(audio_sources[&302].microphone_muted, Some(false));
    assert_eq!(audio_sources[&501].microphone_muted, Some(false));
    assert_eq!(audio_sources[&301].participant_id, "multi-device");
    assert_eq!(audio_sources[&302].participant_id, "multi-device");

    let video_sources = video_sources_from_roster(&roster);
    assert_eq!(
        video_sources.get(&401).map(String::as_str),
        Some("multi-device")
    );
    assert_eq!(
        video_sources.get(&402).map(String::as_str),
        Some("multi-device")
    );
    assert_eq!(
        video_sources.get(&601).map(String::as_str),
        Some("root-streams")
    );

    let speakers = audio_sources
        .values()
        .filter(|source| source.microphone_muted == Some(false))
        .map(|source| source.participant_id.as_str())
        .collect::<HashSet<_>>();
    assert_eq!(speakers, HashSet::from(["multi-device", "root-streams"]));
}

#[test]
fn gallery_uses_one_stable_video_source_per_participant_identity() {
    let sources = HashMap::from([
        (502, "participant-a".to_owned()),
        (501, "participant-a".to_owned()),
        (601, "participant-b".to_owned()),
        (701, "local-participant".to_owned()),
    ]);

    assert_eq!(
        remote_video_gallery_sources(&sources, "local-participant", &HashSet::new(),),
        vec![
            (501, "participant-a".to_owned()),
            (601, "participant-b".to_owned()),
        ]
    );
    assert_eq!(
        remote_video_gallery_sources(&sources, "local-participant", &HashSet::from([502]),),
        vec![
            (502, "participant-a".to_owned()),
            (601, "participant-b".to_owned()),
        ]
    );
}

#[test]
fn network_quality_is_absent_without_statistics_and_bounded_to_four_levels() {
    assert_eq!(network_quality_level(None, None), None);
    assert_eq!(network_quality_level(Some(10.0), Some(0.2)), Some(4));
    assert_eq!(network_quality_level(Some(35.0), Some(0.2)), Some(3));
    assert_eq!(network_quality_level(Some(20.0), Some(4.0)), Some(2));
    assert_eq!(network_quality_level(Some(100.0), Some(0.0)), Some(1));
    assert_eq!(
        network_quality_level(Some(f32::NAN), Some(f32::INFINITY)),
        None
    );
}

#[test]
fn local_network_quality_uses_worst_reported_outbound_stream_and_stays_unknown_without_reports() {
    assert_eq!(aggregate_network_quality([]), None);
    assert_eq!(
        aggregate_network_quality([(Some(10.0), Some(0.0)), (Some(55.0), Some(0.0))]),
        Some(2)
    );
    assert_eq!(
        aggregate_network_quality([(None, None), (Some(20.0), Some(4.0))]),
        Some(2)
    );
}

#[test]
fn participant_preview_throttle_caps_updates_without_delaying_first_frame() {
    let start = StdInstant::now();
    let mut last = None;
    assert!(should_publish_participant_preview(&mut last, start));
    assert!(!should_publish_participant_preview(
        &mut last,
        start + Duration::from_millis(65)
    ));
    assert!(should_publish_participant_preview(
        &mut last,
        start + PARTICIPANT_PREVIEW_INTERVAL
    ));
}

#[test]
fn reaction_feed_deduplicates_echo_and_keeps_local_reaction_after_ack() {
    let now = StdInstant::now();
    let mut feed = MeetingReactionFeed::default();
    feed.reserve_id("reaction-1");
    assert!(!feed.push(
        Some("reaction-1".into()),
        "local-id".into(),
        MeetingReactionKind::Like,
        None,
        1,
        now,
    ));
    feed.forget_id("reaction-1");
    assert!(feed.push(
        Some("reaction-1".into()),
        "local-id".into(),
        MeetingReactionKind::Like,
        None,
        1,
        now,
    ));
    assert_eq!(feed.snapshot().len(), 1);
    assert!(!feed.push(
        Some("reaction-1".into()),
        "local-id".into(),
        MeetingReactionKind::Like,
        None,
        1,
        now,
    ));
}

#[test]
fn reaction_feed_bounds_active_items_and_expires_them() {
    let now = StdInstant::now();
    let mut feed = MeetingReactionFeed::default();
    for index in 0..(MAX_LIVE_REACTIONS + 3) {
        assert!(feed.push(
            Some(format!("reaction-{index}")),
            "remote-id".into(),
            MeetingReactionKind::Heart,
            None,
            1,
            now,
        ));
    }
    assert_eq!(feed.snapshot().len(), MAX_LIVE_REACTIONS);
    assert!(feed.prune(now + LIVE_REACTION_TTL));
    assert!(feed.snapshot().is_empty());
}
