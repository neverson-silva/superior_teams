use super::*;
use crate::ui::i18n::localize_backend_text;
use crate::{
    application::notifications::{
        ChatNotificationUpdate, DesktopEvent, Notice, NotificationAuthorization,
        NotificationPreferences, NotificationQueue, Target,
    },
    infrastructure::local::desktop_notifications::DesktopNotifications,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub(super) struct AppNotifications {
    pub preferences: NotificationPreferences,
    desktop: DesktopNotifications,
    queue: NotificationQueue,
    pending_tests: HashMap<String, bool>,
    generation: Option<u64>,
    call: Option<(String, String)>,
    quiet: bool,
    last_sound: Option<Instant>,
    #[cfg(target_os = "windows")]
    hwnd: Option<usize>,
}

impl AppNotifications {
    pub fn new(preferences: NotificationPreferences, cx: &mut Context<AppRoot>) -> Self {
        let (sender, mut events) = mpsc::unbounded_channel();
        cx.spawn(async move |root, cx| {
            while let Some(event) = events.recv().await {
                if root
                    .update(cx, |root, cx| root.handle_desktop_notification(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            preferences,
            desktop: DesktopNotifications::new(sender),
            queue: NotificationQueue::default(),
            pending_tests: HashMap::new(),
            generation: None,
            call: None,
            quiet: false,
            last_sound: None,
            #[cfg(target_os = "windows")]
            hwnd: None,
        }
    }
    #[cfg(target_os = "windows")]
    pub fn set_window(&mut self, window: &Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.hwnd = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as usize),
                _ => None,
            });
    }
}

impl AppRoot {
    pub(super) fn send_test_notification(&mut self, _cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.notifications.send_test_notification");
        let nonce = uuid::Uuid::new_v4();
        let id = nonce.simple().to_string();
        let samples = [
            (
                "notification.testMessageOne",
                "Teste concluído: as notificações estão funcionando.",
            ),
            (
                "notification.testMessageTwo",
                "Sua próxima mensagem importante vai aparecer aqui.",
            ),
            (
                "notification.testMessageThree",
                "Tudo certo. Você recebeu uma notificação de demonstração.",
            ),
            (
                "notification.testMessageFour",
                "O Superior Teams conseguiu enviar esta notificação.",
            ),
        ];
        let (body_key, body_fallback) = samples[nonce.as_bytes()[0] as usize % samples.len()];
        let mut sound = self.notifications.preferences.sound;
        if sound {
            let now = Instant::now();
            sound = self
                .notifications
                .last_sound
                .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(3));
            if sound {
                self.notifications.last_sound = Some(now);
            }
        }
        let notice = Notice {
            id: id.clone(),
            title: tr(
                self.locale,
                "notification.testTitle",
                "Superior Teams · Notificação de teste",
            )
            .to_string(),
            body: tr(self.locale, body_key, body_fallback).to_string(),
            sound,
            call: false,
            actions: Vec::new(),
        };
        #[cfg(target_os = "macos")]
        {
            let Some(authorization) = self.notifications.desktop.notification_authorization()
            else {
                self.set_notification_test_feedback(
                    "notification.testUnavailable",
                    "O serviço de notificações do macOS não está disponível neste modo de execução.",
                    false,
                    _cx,
                );
                return;
            };
            _cx.spawn(async move |root, cx| {
                let mut status = authorization
                    .await
                    .unwrap_or(NotificationAuthorization::Unavailable);
                if status == NotificationAuthorization::NotDetermined {
                    let decision = root
                        .update(cx, |root, _| root.notifications.desktop.request_authorization())
                        .ok()
                        .flatten();
                    status = if let Some(decision) = decision {
                        if decision.await.unwrap_or(false) {
                            match root
                                .update(cx, |root, _| {
                                    root.notifications.desktop.notification_authorization()
                                })
                                .ok()
                                .flatten()
                            {
                                Some(authorization) => authorization
                                    .await
                                    .unwrap_or(NotificationAuthorization::Unavailable),
                                None => NotificationAuthorization::Unavailable,
                            }
                        } else {
                            NotificationAuthorization::Denied
                        }
                    } else {
                        NotificationAuthorization::Unavailable
                    };
                }
                match status {
                    NotificationAuthorization::Denied => {
                        let _ = root.update(cx, |root, cx| {
                            root.set_notification_test_feedback(
                                "notification.testPermissionDenied",
                                "As notificações estão desativadas para o Superior Teams no macOS. Ative-as nos Ajustes do Sistema.",
                                true,
                                cx,
                            );
                        });
                    }
                    NotificationAuthorization::Enabled
                    | NotificationAuthorization::EnabledWithoutAlerts => {
                        let needs_settings =
                            status == NotificationAuthorization::EnabledWithoutAlerts;
                        let _ = root.update(cx, move |root, cx| {
                            root.show_test_notification(notice, needs_settings, cx);
                        });
                    }
                    NotificationAuthorization::NotDetermined
                    | NotificationAuthorization::Unavailable => {
                        let _ = root.update(cx, |root, cx| {
                            root.set_notification_test_feedback(
                                "notification.testUnavailable",
                                "Não foi possível consultar a autorização de notificações do macOS.",
                                false,
                                cx,
                            );
                        });
                    }
                }
            })
            .detach();
        }
        #[cfg(not(target_os = "macos"))]
        self.show_test_notification(notice, false, _cx);
    }

    fn show_test_notification(
        &mut self,
        notice: Notice,
        settings_needed: bool,
        _cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.notifications.show_test_notification");
        self.notifications
            .pending_tests
            .insert(notice.id.clone(), settings_needed);
        self.notifications.desktop.show(notice);
    }

    fn set_notification_test_feedback(
        &mut self,
        key: &'static str,
        fallback: &'static str,
        settings_needed: bool,
        cx: &mut Context<Self>,
    ) {
        let feedback = tr(self.locale, key, fallback).to_string();
        self.settings.update(cx, |view, cx| {
            view.set_notification_test_feedback(feedback, settings_needed, cx);
        });
    }

    #[cfg(target_os = "macos")]
    pub(super) fn request_startup_permissions(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.request_startup_permissions",
        );
        cx.spawn(async move |root, cx| {
            // CoreGraphics cannot distinguish a refusal from an undecided
            // screen recording permission. Remember the first request.
            let request_screen = load_preferences().macos_screen_permission_requested != Some(true);
            let decision =
                crate::infrastructure::local::media_devices::request_startup_media_access(
                    request_screen,
                );
            if decision.await.is_ok() && request_screen {
                let _ = root.update(cx, |_, _| {
                    let mut preferences = load_preferences();
                    preferences.macos_screen_permission_requested = Some(true);
                    write_preferences(preferences);
                });
            }
        })
        .detach();
    }

    pub(super) fn sync_desktop_notifications(
        &mut self,
        generation: u64,
        authenticated: bool,
        presence: &str,
        meeting_state: &str,
        cx: &mut Context<Self>,
    ) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.sync_desktop_notifications",
        );
        let backend = Pin::new(&mut self.backend).rust_mut();
        let updates = std::mem::take(&mut backend.notification_updates);
        let next_generation = authenticated.then_some(generation);
        if self.notifications.generation != next_generation {
            for id in self.notifications.queue.reset() {
                self.notifications.desktop.close(&id);
            }
            self.notifications.call = None;
            self.notifications.last_sound = None;
            self.notifications.generation = next_generation;
            self.update_notification_badge(false, cx);
        }
        if !authenticated {
            return;
        }
        let dnd = matches!(
            presence.to_ascii_lowercase().as_str(),
            "donotdisturb" | "dnd" | "presenting" | "focusing"
        );
        let calling = matches!(
            meeting_state,
            "starting" | "joining" | "connecting" | "connected" | "reconnecting" | "inLobby"
        ) || self.active_other_device_call.is_some();
        let quiet = dnd || (self.notifications.preferences.mute_during_calls && calling);
        if quiet && !self.notifications.quiet {
            self.hide_desktop_messages();
        }
        self.notifications.quiet = quiet;

        let selected = self.chat.read(cx).selected_chat_id().to_owned();
        self.sync_call_notification(dnd);
        for update in updates {
            let event = match update {
                ChatNotificationUpdate::Read(chat) => {
                    self.clear_chat_notifications(&chat, cx);
                    continue;
                }
                ChatNotificationUpdate::Incoming(event) if !quiet => event,
                ChatNotificationUpdate::Incoming(_) => continue,
            };
            if event.generation != generation || !event.allows(self.notifications.preferences) {
                continue;
            }
            let detached_active =
                self.detached_chat_windows
                    .get(&event.chat_id)
                    .is_some_and(|entry| {
                        entry
                            .handle
                            .update(cx, |_, window, _| window.is_window_active())
                            .unwrap_or(false)
                    });
            if detached_active
                || (self.main_window_active
                    && self.page == NavigationTarget::Chat
                    && selected == event.chat_id)
            {
                continue;
            }
            let generic = tr(self.locale, "notification.generic", "Notificação").to_string();
            let (title, body) = if self.notifications.preferences.preview {
                let body = localize_backend_text(self.locale, &event.preview)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let body: String = body.chars().take(240).collect();
                (
                    event.title.clone(),
                    if body.is_empty() { generic } else { body },
                )
            } else {
                (String::new(), generic)
            };
            let actions = [
                ("reply", "notification.reply", "Responder"),
                ("read", "notification.read", "Marcar como lida"),
                ("hide", "notification.hide", "Ocultar todas"),
            ]
            .into_iter()
            .map(|(action, key, fallback)| (action, tr(self.locale, key, fallback).to_string()))
            .collect();
            self.notifications.queue.push(
                Notice {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    title,
                    body,
                    sound: self.notifications.preferences.sound,
                    call: false,
                    actions,
                },
                Target::Message {
                    chat_id: event.chat_id,
                    message_id: event.message_id,
                    title: event.title,
                },
            );
        }
        self.drain_desktop_notifications(cx);
    }

    pub(super) fn sync_call_notification(&mut self, dnd: bool) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.notifications.sync_call_notification");
        let incoming = self.active_incoming_call.as_ref().filter(|_| !dnd);
        if self
            .notifications
            .call
            .as_ref()
            .map(|(call, _)| call.as_str())
            == incoming.map(|data| data.call_id.as_str())
        {
            return;
        }
        if let Some((_, id)) = self.notifications.call.take() {
            self.notifications.desktop.close(&id);
            self.notifications.queue.remove(&id);
        }
        let Some(data) = incoming else { return };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut actions = vec![(
            "accept",
            tr(self.locale, "notification.accept", "Atender").to_string(),
        )];
        if data.has_video_offer {
            actions.push((
                "video",
                tr(self.locale, "notification.video", "Atender com vídeo").to_string(),
            ));
        }
        actions.push((
            "decline",
            tr(self.locale, "notification.decline", "Recusar").to_string(),
        ));
        let evicted = self
            .notifications
            .queue
            .remember(id.clone(), Target::Call(data.call_id.clone()));
        if let Some(evicted) = evicted {
            self.notifications.desktop.close(&evicted);
        }
        self.notifications.call = Some((data.call_id.clone(), id.clone()));
        self.notifications.desktop.show(Notice {
            id,
            title: if data.subject.is_empty() {
                data.caller_name.clone()
            } else {
                data.subject.clone()
            },
            body: tr(
                self.locale,
                if data.has_video_offer {
                    "notification.videoCall"
                } else {
                    "notification.voiceCall"
                },
                "Chamada recebida",
            )
            .to_string(),
            sound: true,
            call: true,
            actions,
        });
    }

    fn drain_desktop_notifications(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.drain_desktop_notifications",
        );
        if self.notifications.quiet {
            return;
        }
        while let Some((mut notice, evicted)) = self.notifications.queue.next() {
            if let Some(id) = evicted {
                self.notifications.desktop.close(&id);
            }
            if notice.sound {
                let now = Instant::now();
                notice.sound = self
                    .notifications
                    .last_sound
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(3));
                if notice.sound {
                    self.notifications.last_sound = Some(now);
                }
            }
            let id = notice.id.clone();
            self.notifications.desktop.show(notice);
            cx.spawn(async move |root, cx| {
                cx.background_executor().timer(Duration::from_secs(7)).await;
                let _ = root.update(cx, |root, cx| {
                    root.notifications.queue.release_slot(&id);
                    root.drain_desktop_notifications(cx);
                });
            })
            .detach();
        }
    }

    fn handle_desktop_notification(&mut self, event: DesktopEvent, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.handle_desktop_notification",
        );
        match &event {
            DesktopEvent::Shown(id) => {
                if let Some(settings_needed) = self.notifications.pending_tests.remove(id) {
                    if settings_needed {
                        self.set_notification_test_feedback(
                            "notification.testSentWithoutAlerts",
                            "O macOS aceitou o teste, mas os alertas em banner estão desativados. Confira os Ajustes do Sistema.",
                            true,
                            cx,
                        );
                    } else {
                        self.set_notification_test_feedback(
                            "notification.testSent",
                            "O macOS aceitou a notificação. Se ela não apareceu, confira o modo Foco e os Ajustes do app.",
                            false,
                            cx,
                        );
                    }
                    return;
                }
            }
            DesktopEvent::Closed(id) => {
                if self.notifications.pending_tests.remove(id).is_some() {
                    self.set_notification_test_feedback(
                        "notification.testFailed",
                        "O macOS não aceitou a notificação. Confira os Ajustes do Sistema e o modo Foco.",
                        true,
                        cx,
                    );
                    return;
                }
            }
            DesktopEvent::Action { id, .. } => {
                if self.notifications.pending_tests.remove(id).is_some() {
                    return;
                }
            }
        }
        if self.backend.rust().auth_state != AUTHENTICATED
            || self.notifications.generation
                != Some(
                    self.backend
                        .rust()
                        .startup_generation
                        .load(Ordering::Acquire),
                )
        {
            return;
        }
        match event {
            DesktopEvent::Shown(id) => {
                if self.notifications.queue.shown(&id) {
                    self.update_notification_badge(true, cx);
                }
            }
            DesktopEvent::Closed(id) => {
                self.notifications.queue.remove(&id);
                self.notifications.desktop.close(&id);
            }
            DesktopEvent::Action { id, action, reply } => {
                let Some(target) = self.notifications.queue.target(&id).cloned() else {
                    return;
                };
                match target {
                    Target::Message {
                        chat_id,
                        message_id,
                        title,
                    } => match action.as_str() {
                        "hide" => self.hide_desktop_messages(),
                        "read" => {
                            Pin::new(&mut self.backend).mark_chat_read_from_list(chat_id.clone());
                            self.clear_chat_notifications(&chat_id, cx);
                        }
                        "reply" if reply.as_ref().is_some_and(|text| !text.trim().is_empty()) => {
                            let text: String = reply
                                .unwrap_or_default()
                                .trim()
                                .chars()
                                .take(4000)
                                .collect();
                            Pin::new(&mut self.backend).send_message(
                                chat_id.clone(),
                                text,
                                "[]".into(),
                                false,
                                uuid::Uuid::new_v4().to_string(),
                            );
                            Pin::new(&mut self.backend).mark_chat_read_from_list(chat_id.clone());
                            self.clear_chat_notifications(&chat_id, cx);
                        }
                        "default" | "reply" => {
                            cx.activate(true);
                            if let Some(window) = self.main_window {
                                let _ = gpui::AnyWindowHandle::from(window)
                                    .update(cx, |_, window, _| window.activate_window());
                            }
                            self.open_message_result(chat_id.clone(), message_id, Some(title), cx);
                            if action == "reply"
                                && let Some(handle) = self.main_window
                            {
                                let chat = self.chat.clone();
                                let _ = gpui::AnyWindowHandle::from(handle).update(
                                    cx,
                                    |_, window, _| {
                                        window.on_next_frame(move |window, cx| {
                                            chat.update(cx, |view, cx| {
                                                view.focus_notification_reply(&chat_id, window, cx);
                                            });
                                        });
                                    },
                                );
                            }
                            cx.notify();
                        }
                        _ => {}
                    },
                    Target::Call(call) => {
                        if let Some(data) = self
                            .active_incoming_call
                            .clone()
                            .filter(|data| data.call_id == call)
                        {
                            match action.as_str() {
                                "accept" | "video" => {
                                    cx.activate(true);
                                    self.accept_incoming_call_overlay(&data, action == "video", cx);
                                }
                                "decline" => {
                                    self.decline_incoming_call_overlay(cx);
                                }
                                "default" => {
                                    cx.activate(true);
                                    if let Some(window) = self.main_window {
                                        let _ = gpui::AnyWindowHandle::from(window)
                                            .update(cx, |_, window, _| window.activate_window());
                                    }
                                }
                                _ => {}
                            }
                            self.sync_call_notification(false);
                            cx.notify();
                        }
                    }
                }
            }
        }
        self.drain_desktop_notifications(cx);
    }

    pub(super) fn shutdown_desktop_notifications(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.shutdown_desktop_notifications",
        );
        for id in self.notifications.queue.reset() {
            self.notifications.desktop.close(&id);
        }
        self.update_notification_badge(false, cx);
    }

    pub(super) fn hide_desktop_messages(&mut self) {
        for id in self.notifications.queue.clear_messages() {
            self.notifications.desktop.close(&id);
        }
    }

    pub(super) fn clear_chat_notifications(&mut self, chat: &str, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.clear_chat_notifications",
        );
        let before = self.notifications.queue.badge();
        for id in self.notifications.queue.read_chat(chat) {
            self.notifications.desktop.close(&id);
        }
        if self.notifications.queue.badge() != before {
            self.update_notification_badge(false, cx);
        }
    }

    pub(super) fn update_notification_badge(&self, attention: bool, _cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.update_notification_badge",
        );
        #[cfg(target_os = "windows")]
        let hwnd = self.notifications.hwnd;
        #[cfg(not(target_os = "windows"))]
        let hwnd = None;
        self.notifications.desktop.badge(
            self.last_rail_unread_counts
                .0
                .saturating_add(self.last_rail_unread_counts.1),
            hwnd,
            attention && !self.main_window_active,
        );
    }
}
