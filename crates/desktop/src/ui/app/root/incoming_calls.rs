use super::*;
use crate::{
    domain::incoming_call::{IncomingCallAction, IncomingCallPhase},
    ui::{
        meeting::incoming_call_notification::{
            INCOMING_NOTIFICATION_HEIGHT, INCOMING_NOTIFICATION_WIDTH, IncomingCallNotificationView,
        },
        windowing::incoming_call_surface::IncomingSurface,
    },
};

impl AppRoot {
    pub(super) fn close_incoming_notification(&mut self, cx: &mut Context<Self>) {
        self.cancel_window_open(WindowRole::IncomingCall);
        self.incoming_notification_id = None;
        if let Some(window) = self.incoming_notification.take() {
            let _ = window.update(cx, |view, _, cx| view.exit(cx));
        }
    }

    pub(super) fn sync_incoming_notification(&mut self, dnd: bool, cx: &mut Context<Self>) {
        let data = self.active_incoming_call.clone().filter(|data| {
            !data.phase.is_terminal()
                && data.generation
                    == self
                        .backend
                        .rust()
                        .startup_generation
                        .load(Ordering::Acquire)
        });
        let Some(mut data) = data else {
            self.close_incoming_notification(cx);
            self.incoming_ringtone = None;
            self.dismissed_incoming_id = None;
            self.incoming_native_fallback_id = None;
            return;
        };
        self.close_incoming_call_tests(cx);
        let suppressed = dnd || self.dismissed_incoming_id.as_deref() == Some(&data.call_id);
        if suppressed {
            self.close_incoming_notification(cx);
            self.incoming_ringtone = None;
            return;
        }
        // The existing privacy switch applies to identity and meeting context
        // on the desktop too. The callback retains the original call identity.
        let avatar = if self.notifications.preferences.preview {
            self.chat_profile_cache
                .photo(&data.caller_id)
                .map(|source| source.to_string())
        } else {
            None
        };
        if !self.notifications.preferences.preview {
            data.caller_name.clear();
            data.subject.clear();
        }
        if data.phase == IncomingCallPhase::Ringing && self.notifications.preferences.sound {
            if self
                .incoming_ringtone
                .as_ref()
                .is_none_or(|ring| ring.call_id != data.call_id)
                && self.incoming_native_fallback_id.as_deref() != Some(&data.call_id)
            {
                self.incoming_ringtone = Some(
                    crate::infrastructure::local::incoming_call_ringtone::IncomingRingtone::start(
                        data.call_id.clone(),
                        self.device_settings.speaker_id.clone(),
                    ),
                );
            }
        } else {
            self.incoming_ringtone = None;
        }
        #[cfg(target_os = "linux")]
        if crate::ui::windowing::notification_policy::uses_gnome_banner_queue() {
            self.close_incoming_notification(cx);
            self.incoming_native_fallback_id = Some(data.call_id.clone());
            return;
        }
        if self.incoming_notification_id.as_deref() == Some(&data.call_id) {
            if let Some(window) = self.incoming_notification {
                let _ = window.update(cx, |view, _, cx| view.update_data(data, avatar, cx));
            }
            return;
        }
        if self.incoming_native_fallback_id.as_deref() == Some(&data.call_id) {
            return;
        }
        self.close_incoming_notification(cx);
        self.incoming_notification_id = Some(data.call_id.clone());
        let generation = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let sender = self.intent_sender.clone();
        let call_id = data.call_id.clone();
        let on_action: Arc<dyn Fn(IncomingCallAction)> = Arc::new(move |action| {
            let _ = sender.send(AppIntent::IncomingCall {
                call_id: call_id.clone(),
                generation,
                action,
            });
        });
        let Some(options) = crate::ui::windowing::incoming_call_surface::notification_options(
            cx,
            self.main_window_display_id,
        ) else {
            self.incoming_native_fallback_id = Some(data.call_id);
            return;
        };
        let locale = self.locale;
        let theme = self.theme;
        let glass = self.appearance_settings.incoming_call_glass;
        let solid = theme.variant == ThemeVariant::HighContrast;
        let finished_id = data.call_id.clone();
        self.open_tracked_window(
            WindowOpenKey::Role(WindowRole::IncomingCall),
            options,
            move |window, cx| {
                window.set_window_title("Superior Teams · Incoming call");
                let surface = IncomingSurface::configure(window, glass, solid);
                let close_action = on_action.clone();
                window.on_window_should_close(cx, move |_, _| {
                    close_action(IncomingCallAction::Dismiss);
                    false
                });
                cx.new(|cx| {
                    let mut view = IncomingCallNotificationView::new(
                        data.clone(),
                        locale,
                        theme,
                        surface,
                        false,
                        on_action,
                    );
                    view.update_data(data, avatar, cx);
                    view
                })
            },
            move |root, handle, cx| {
                if root.incoming_notification_id.as_deref() != Some(&finished_id) {
                    return;
                }
                root.incoming_notification = handle;
                if handle.is_none() {
                    root.incoming_native_fallback_id = Some(finished_id);
                    root.incoming_ringtone = None;
                    root.sync_call_notification(false, cx);
                }
            },
            cx,
        );
    }

    pub(super) fn handle_incoming_call_action(
        &mut self,
        call_id: String,
        generation: u64,
        action: IncomingCallAction,
        cx: &mut Context<Self>,
    ) {
        if generation
            != self
                .backend
                .rust()
                .startup_generation
                .load(Ordering::Acquire)
        {
            return;
        }
        let Some(data) = self
            .active_incoming_call
            .clone()
            .filter(|data| data.call_id == call_id && data.phase == IncomingCallPhase::Ringing)
        else {
            return;
        };
        if action == IncomingCallAction::Dismiss {
            self.dismissed_incoming_id = Some(call_id);
            self.close_incoming_notification(cx);
            self.incoming_ringtone = None;
            return;
        }
        if action == IncomingCallAction::Decline {
            Pin::new(&mut self.backend).decline_incoming_call_id(call_id);
            self.incoming_ringtone = None;
            self.close_incoming_notification(cx);
            return;
        }
        if action == IncomingCallAction::AcceptVideo && !data.has_video_offer {
            return;
        }
        if self.backend.rust().meeting_call_busy
            || self.pending_meeting_join.is_some()
            || self.meeting_join_controller.active().is_some()
        {
            self.service_notice = Some(
                tr(
                    self.locale,
                    "incoming.activeCall",
                    "Encerre a chamada atual para atender a outra chamada.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        self.incoming_ringtone = None;
        self.dismissed_incoming_id = Some(call_id.clone());
        self.close_incoming_notification(cx);
        let camera = action == IncomingCallAction::AcceptVideo;
        let title = if data.subject.is_empty() {
            data.caller_name.clone()
        } else {
            data.subject.clone()
        };
        let config = crate::application::meeting_join::JoinConfiguration {
            target: crate::application::meeting_join::JoinTarget::Existing,
            meeting_title: title,
            join_url: String::new(),
            meeting_data_json: serde_json::json!({"_incomingCallId":call_id}).to_string(),
            camera_enabled: camera,
            camera_device_id: self.device_settings.camera_id.clone(),
            microphone_enabled: true,
            microphone_device_id: self.device_settings.microphone_id.clone(),
            speaker_device_id: self.device_settings.speaker_id.clone(),
            audio_mode: crate::application::meeting_join::JoinAudioMode::Computer,
            transfer_other_devices: false,
            background_choice: "none".into(),
            invite_on_join: false,
            account_display_name: String::new(),
        };
        self.open_meeting_prejoin_window(cx);
        self.begin_meeting_join_with_config(config, false, cx);
    }
}
