use std::collections::HashMap;

use fastframe_notifications::{App, Client, Event, Handle, Notification, Sound};
use tokio::sync::mpsc::UnboundedSender;

use crate::application::notifications::{DesktopEvent, Notice};

#[cfg(target_os = "linux")]
use super::DESKTOP_APP_ID;

/// One FastFrame client per application process. Its own bounded worker keeps
/// native service calls off GPUI and the Tokio runtime that owns the app.
pub(crate) struct NativeNotifications {
    client: Client,
    handles: HashMap<String, Handle>,
    events: UnboundedSender<DesktopEvent>,
}

impl NativeNotifications {
    pub fn new(
        events: UnboundedSender<DesktopEvent>,
    ) -> Result<Self, fastframe_notifications::Error> {
        #[cfg(target_os = "windows")]
        let app = App::new("SuperiorTeams.Desktop", "Superior Teams");
        #[cfg(target_os = "linux")]
        let app = App::new(DESKTOP_APP_ID, "Superior Teams")
            .desktop_entry(DESKTOP_APP_ID)
            .icon(DESKTOP_APP_ID);

        Ok(Self {
            client: Client::new(app)?,
            handles: HashMap::new(),
            events,
        })
    }

    pub fn show(&mut self, notice: Notice) {
        let id = notice.id.clone();
        let title = if notice.title.trim().is_empty() {
            notice
                .sender_name
                .as_deref()
                .filter(|sender| !sender.trim().is_empty())
                .unwrap_or("Superior Teams")
                .to_owned()
        } else {
            notice.title.clone()
        };
        let body = native_body(&notice);
        let mut notification = Notification::new(title)
            .body(body)
            .key(id.clone())
            .sound(if notice.sound && !notice.call {
                Sound::Default
            } else {
                Sound::Silent
            })
            .category(if notice.call {
                "call.incoming"
            } else {
                "im.received"
            });
        for (action, label) in native_actions(&notice) {
            notification = notification.action(action, label);
        }

        let events = self.events.clone();
        let event_id = id.clone();
        match self.client.show_with(notification, move |event| {
            let desktop_event = match event {
                Event::Shown => {
                    tracing::info!(
                        target: "superior_teams::notification",
                        event = "native_accepted",
                        backend = "fastframe",
                    );
                    Some(DesktopEvent::Shown(event_id.clone()))
                }
                Event::Activated { .. } => Some(DesktopEvent::Action {
                    id: event_id.clone(),
                    action: "default".to_owned(),
                    reply: None,
                }),
                Event::Action { id: action, .. } => Some(DesktopEvent::Action {
                    id: event_id.clone(),
                    action,
                    reply: None,
                }),
                Event::Failed(error) => {
                    tracing::warn!(
                        target: "superior_teams::notification",
                        event = "native_delivery_failed",
                        backend = "fastframe",
                        reason = %error,
                    );
                    Some(DesktopEvent::Closed(event_id.clone()))
                }
                Event::Dismissed | Event::Closed => Some(DesktopEvent::Closed(event_id.clone())),
                _ => None,
            };
            if let Some(desktop_event) = desktop_event {
                let _ = events.send(desktop_event);
            }
        }) {
            Ok(handle) => {
                self.handles.insert(id, handle);
            }
            Err(error) => {
                eprintln!("[notification] native backend could not queue a notification: {error}");
                let _ = self.events.send(DesktopEvent::Closed(id));
            }
        }
    }

    pub fn close(&mut self, id: &str) {
        if let Some(handle) = self.handles.remove(id) {
            handle.close();
        }
    }
}

fn native_body(notice: &Notice) -> String {
    notice.body.clone()
}

fn native_actions(notice: &Notice) -> Vec<(String, String)> {
    notice
        .actions
        .iter()
        // Native notification buttons cannot supply inline text. Keep reply
        // available only on the custom GPUI surface.
        .filter(|(action, _)| *action != "reply")
        .take(4)
        .map(|(action, label)| ((*action).to_owned(), label.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(preview_enabled: bool) -> Notice {
        Notice {
            id: "message-test".to_owned(),
            title: "Conversation".to_owned(),
            body: "private message body".to_owned(),
            sender_name: Some("Sender".to_owned()),
            sender_id: Some("sender-id".to_owned()),
            preview_enabled,
            is_message: true,
            sound: false,
            call: false,
            actions: vec![
                ("reply", "Reply".to_owned()),
                ("read", "Mark as read".to_owned()),
            ],
        }
    }

    #[test]
    fn native_fallback_never_forwards_hidden_message_content_or_reply() {
        let mut notice = notice(false);
        notice.sanitize_hidden_message_preview("Enviou uma mensagem");
        assert_eq!(native_body(&notice), "Enviou uma mensagem");
        assert_eq!(
            native_actions(&notice),
            [("read".to_owned(), "Mark as read".to_owned())]
        );
    }

    #[test]
    fn native_fallback_preserves_allowed_preview() {
        let notice = notice(true);
        assert_eq!(native_body(&notice), "private message body");
        assert_eq!(native_actions(&notice).len(), 2);
    }
}
