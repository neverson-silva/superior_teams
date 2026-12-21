#![cfg(target_os = "linux")]
#![allow(dead_code)]

#[path = "../src/application/notifications.rs"]
mod notifications;

use notifications::{GNOME_BANNER_MAX_AGE, Notice, NotificationQueue, Target};
use std::time::{Duration, Instant};

fn push(queue: &mut NotificationQueue, number: usize, chat: usize, gnome: bool) {
    queue.push(
        Notice {
            id: number.to_string(),
            title: format!("Chat {chat}"),
            body: format!("Message {number}"),
            sender_name: Some(format!("Sender {number}")),
            sender_id: Some(format!("sender-{number}")),
            preview_enabled: true,
            is_message: true,
            sound: false,
            call: false,
            actions: vec![("reply", "Reply".into())],
        },
        Target::Message {
            chat_id: chat.to_string(),
            message_id: number.to_string(),
            title: format!("Chat {chat}"),
        },
        gnome,
    );
}

#[test]
fn four_banners_wait_for_the_current_window_to_finish() {
    let mut queue = NotificationQueue::default();
    for number in 1..=4 {
        push(&mut queue, number, number, true);
    }
    for number in 1..=4 {
        let id = number.to_string();
        assert_eq!(queue.next(true).unwrap().0.id, id);
        assert!(queue.next(true).is_none());
        // A dismiss action removes the target before the window finishes.
        queue.remove(&id);
        assert!(queue.next(true).is_none());
        assert!(!queue.finish_gnome("stale"));
        assert!(queue.finish_gnome(&id));
    }
    assert!(queue.next(true).is_none());
}

#[test]
fn grouping_replaces_only_pending_banners_with_the_latest_sender_and_target() {
    let mut queue = NotificationQueue::default();
    push(&mut queue, 1, 7, true);
    assert_eq!(queue.next(true).unwrap().0.id, "1");
    push(&mut queue, 2, 7, true);
    push(&mut queue, 3, 8, true);
    push(&mut queue, 4, 7, true);
    assert!(
        matches!(queue.target("1"), Some(Target::Message { message_id, .. }) if message_id == "1")
    );
    assert_eq!(queue.badge(), 0);
    assert!(queue.finish_gnome("1"));
    let grouped = queue.next(true).unwrap().0;
    assert_eq!(grouped.id, "4");
    assert_eq!(grouped.sender_name.as_deref(), Some("Sender 4"));
    assert_eq!(grouped.actions[0].0, "reply");
    assert!(
        matches!(queue.target("4"), Some(Target::Message { message_id, .. }) if message_id == "4")
    );
    assert!(queue.finish_gnome("4"));
    assert_eq!(queue.next(true).unwrap().0.id, "3");
}

#[test]
fn twenty_banners_are_bounded_and_old_items_expire_without_marking_read() {
    let mut queue = NotificationQueue::default();
    push(&mut queue, 0, 0, true);
    assert_eq!(queue.next(true).unwrap().0.id, "0");
    assert!(queue.shown("0"));
    for number in 1..=20 {
        push(&mut queue, number, number, true);
    }
    let expired =
        queue.expire_gnome_banners(Instant::now() + GNOME_BANNER_MAX_AGE + Duration::from_secs(1));
    assert_eq!(
        expired,
        (5..=20).map(|id| id.to_string()).collect::<Vec<_>>()
    );
    assert_eq!(queue.badge(), 1);
    assert!(queue.finish_gnome("0"));
    assert!(queue.next(true).is_none());
}

#[test]
fn account_reset_keeps_the_slot_until_the_old_window_closes() {
    let mut queue = NotificationQueue::default();
    push(&mut queue, 1, 1, true);
    queue.next(true).unwrap();
    assert_eq!(queue.reset(), vec!["1"]);
    push(&mut queue, 2, 2, true);
    assert!(queue.next(true).is_none());
    assert!(queue.finish_gnome("1"));
    assert_eq!(queue.next(true).unwrap().0.id, "2");
}

#[test]
fn an_external_read_receipt_does_not_remove_a_reply_in_progress() {
    let mut queue = NotificationQueue::default();
    push(&mut queue, 1, 1, true);
    queue.next(true).unwrap();
    assert!(queue.shown("1"));
    push(&mut queue, 2, 1, true);
    assert!(queue.read_chat("1", Some("1")).is_empty());
    assert!(queue.target("1").is_some());
    assert_eq!(queue.badge(), 0);
    assert!(queue.finish_gnome("1"));
    assert!(queue.next(true).is_none());
}

#[test]
fn other_desktops_retain_three_independent_slots() {
    let mut queue = NotificationQueue::default();
    for number in 1..=4 {
        push(&mut queue, number, 1, false);
    }
    for number in 1..=3 {
        assert_eq!(queue.next(false).unwrap().0.id, number.to_string());
    }
    assert!(queue.next(false).is_none());
    queue.release_slot("2");
    assert_eq!(queue.next(false).unwrap().0.id, "4");
}
