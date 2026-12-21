use super::*;
use crate::{
    domain::incoming_call::{IncomingCallAction, IncomingCallSnapshot},
    ui::{
        meeting::incoming_call_notification::IncomingCallNotificationView,
        windowing::incoming_call_surface::{IncomingSurface, notification_options},
    },
};
use std::time::Duration;

const TEST_DURATION: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct NotificationTests {
    incoming_id: Option<String>,
    incoming_window: Option<WindowHandle<IncomingCallNotificationView>>,
    incoming_timeout: Option<gpui::Task<()>>,
    incoming_ringtone:
        Option<crate::infrastructure::local::incoming_call_ringtone::IncomingRingtone>,
    pub(super) meeting_timeout: Option<gpui::Task<()>>,
}

impl AppRoot {
    pub(super) fn close_incoming_call_test(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.notification_tests.incoming_id.as_deref() != Some(id) {
            return;
        }
        self.window_open_requests
            .remove(&WindowOpenKey::Notification(id.to_owned()));
        #[cfg(target_os = "linux")]
        if crate::ui::windowing::notification_policy::uses_gnome_banner_queue() {
            self.close_linux_notification(id, cx);
        }
        self.notification_tests.incoming_id = None;
        self.notification_tests.incoming_timeout = None;
        self.notification_tests.incoming_ringtone = None;
        if let Some(window) = self.notification_tests.incoming_window.take() {
            let _ = window.update(cx, |view, _, cx| view.exit(cx));
        }
    }

    pub(super) fn close_incoming_call_tests(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.notification_tests.incoming_id.clone() {
            self.close_incoming_call_test(&id, cx);
        }
    }

    pub(super) fn test_incoming_call_notification(&mut self, cx: &mut Context<Self>) {
        if self
            .active_incoming_call
            .as_ref()
            .is_some_and(|call| !call.phase.is_terminal())
        {
            self.notification_test_busy(cx);
            return;
        }
        self.close_incoming_call_tests(cx);
        let id = format!("incoming-test:{}", uuid::Uuid::new_v4());
        self.notification_tests.incoming_id = Some(id.clone());
        let locale = self.locale;
        let theme = self.theme;
        let glass = self.appearance_settings.incoming_call_glass;
        let data = IncomingCallSnapshot {
            call_id: id.clone(),
            caller_name: tr(locale, "notification.testCaller", "Pessoa de demonstração")
                .to_string(),
            subject: tr(locale, "notification.simulation", "Notificação de teste").to_string(),
            has_video_offer: true,
            ..Default::default()
        };
        #[cfg(target_os = "linux")]
        if crate::ui::windowing::notification_policy::uses_gnome_banner_queue() {
            self.show_linux_incoming_call_test(data, cx);
            return;
        }
        let Some(options) = notification_options(cx, self.main_window_display_id) else {
            self.close_incoming_call_test(&id, cx);
            self.notification_test_unavailable(cx);
            return;
        };
        let sender = self.intent_sender.clone();
        let action_id = id.clone();
        let on_action: Arc<dyn Fn(IncomingCallAction)> = Arc::new(move |_| {
            let _ = sender.send(AppIntent::IncomingCallTestAction {
                id: action_id.clone(),
            });
        });
        self.open_tracked_window(
            WindowOpenKey::Notification(id.clone()),
            options,
            move |window, cx| {
                window.set_window_title("Superior Teams");
                let surface = IncomingSurface::configure(
                    window,
                    glass,
                    theme.variant == ThemeVariant::HighContrast,
                );
                let close_action = on_action.clone();
                window.on_window_should_close(cx, move |_, _| {
                    close_action(IncomingCallAction::Dismiss);
                    false
                });
                cx.new(|_| {
                    IncomingCallNotificationView::new(
                        data, locale, theme, surface, false, on_action,
                    )
                })
            },
            move |root, handle, cx| {
                root.notification_tests.incoming_window = handle;
                if handle.is_none() {
                    root.close_incoming_call_test(&id, cx);
                    root.notification_test_unavailable(cx);
                    return;
                }
                root.incoming_call_test_shown(id, cx);
            },
            cx,
        );
    }

    pub(super) fn incoming_call_test_shown(&mut self, id: String, cx: &mut Context<Self>) {
        if self.notification_tests.incoming_id.as_deref() != Some(id.as_str()) {
            return;
        }
        if self.notifications.preferences.sound
            && self.notification_tests.incoming_ringtone.is_none()
        {
            self.notification_tests.incoming_ringtone = Some(
                crate::infrastructure::local::incoming_call_ringtone::IncomingRingtone::start(
                    id.clone(),
                    self.device_settings.speaker_id.clone(),
                ),
            );
        }
        self.notification_test_shown(cx);
        self.notification_tests.incoming_timeout = Some(cx.spawn(async move |root, cx| {
            cx.background_executor().timer(TEST_DURATION).await;
            let _ = root.update(cx, |root, cx| root.close_incoming_call_test(&id, cx));
        }));
    }

    pub(super) fn test_meeting_started_notification(&mut self, cx: &mut Context<Self>) {
        if self
            .active_meeting_toast
            .as_ref()
            .is_some_and(|notice| !notice.is_test)
        {
            self.notification_test_busy(cx);
            return;
        }
        self.show_meeting_toast(
            MeetingToastData {
                is_test: true,
                notification_id: format!("meeting-test:{}", uuid::Uuid::new_v4()),
                title: tr(
                    self.locale,
                    "notification.testMeetingTitle",
                    "Reunião de demonstração",
                )
                .to_string(),
                starts_at: String::new(),
                organizer_name: tr(self.locale, "meeting.startedNow", "Reunião iniciada agora")
                    .to_string(),
                join_url: String::new(),
                chat_target: String::new(),
            },
            cx,
        );
    }

    pub(super) fn meeting_notification_test_opened(
        &mut self,
        id: String,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        if !shown {
            self.close_meeting_toast(cx);
            self.notification_test_unavailable(cx);
            return;
        }
        self.notification_test_shown(cx);
        self.notification_tests.meeting_timeout = Some(cx.spawn(async move |root, cx| {
            cx.background_executor().timer(TEST_DURATION).await;
            let _ = root.update(cx, |root, cx| {
                if root
                    .active_meeting_toast
                    .as_ref()
                    .is_some_and(|notice| notice.is_test && notice.notification_id == id)
                {
                    root.close_meeting_toast(cx);
                }
            });
        }));
    }

    fn notification_test_shown(&mut self, cx: &mut Context<Self>) {
        self.set_notification_test_feedback(
            "notification.simulationShown",
            "Teste aberto por 20 segundos. Os botões apenas encerram a simulação.",
            false,
            cx,
        );
    }

    fn notification_test_busy(&mut self, cx: &mut Context<Self>) {
        self.set_notification_test_feedback(
            "notification.simulationBusy",
            "Feche a notificação real antes de iniciar este teste.",
            false,
            cx,
        );
    }

    fn notification_test_unavailable(&mut self, cx: &mut Context<Self>) {
        self.set_notification_test_feedback(
            "notification.testUnavailable",
            "Não foi possível exibir a notificação neste ambiente.",
            false,
            cx,
        );
    }
}
