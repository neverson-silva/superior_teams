use super::*;
#[cfg(target_os = "macos")]
use crate::application::notifications::NotificationAuthorization;
use crate::ui::i18n::localize_backend_text;
#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    all(target_os = "macos", feature = "dev-profiling")
))]
use crate::ui::notifications::DesktopNotificationView;
use crate::{
    application::notifications::{
        ChatNotificationUpdate, DesktopEvent, Notice, NotificationPreferences, NotificationQueue,
        Target,
    },
    infrastructure::local::desktop_notifications::DesktopNotifications,
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

pub(super) struct AppNotifications {
    pub preferences: NotificationPreferences,
    desktop: DesktopNotifications,
    #[cfg(any(
        target_os = "linux",
        target_os = "windows",
        all(target_os = "macos", feature = "dev-profiling")
    ))]
    events: mpsc::UnboundedSender<DesktopEvent>,
    #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
    custom_preview_tests: std::collections::HashSet<String>,
    #[cfg(target_os = "linux")]
    native_test_ids: HashSet<String>,
    custom_fallback_notices: HashMap<String, Notice>,
    queue: NotificationQueue,
    pending_tests: HashMap<String, bool>,
    test_notice_ids: HashSet<String>,
    timeout_controls: HashMap<String, tokio::sync::watch::Sender<bool>>,
    pending_reply_sends: HashMap<String, String>,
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
            desktop: DesktopNotifications::new(sender.clone()),
            #[cfg(any(
                target_os = "linux",
                target_os = "windows",
                all(target_os = "macos", feature = "dev-profiling")
            ))]
            events: sender,
            #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
            custom_preview_tests: std::collections::HashSet::new(),
            #[cfg(target_os = "linux")]
            native_test_ids: HashSet::new(),
            custom_fallback_notices: HashMap::new(),
            queue: NotificationQueue::default(),
            pending_tests: HashMap::new(),
            test_notice_ids: HashSet::new(),
            timeout_controls: HashMap::new(),
            pending_reply_sends: HashMap::new(),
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
            sender_name: Some(
                tr(self.locale, "notification.testSender", "Superior Teams").to_string(),
            ),
            sender_id: None,
            preview_enabled: self.notifications.preferences.preview,
            is_message: false,
            sound,
            call: false,
            actions: Vec::new(),
        };
        #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
        if std::env::var("SUPERIOR_TEAMS_CUSTOM_NOTIFICATION_PREVIEW")
            .is_ok_and(|value| value == "1")
        {
            let mut notice = notice;
            notice.sender_name = Some("Ana Costa".to_owned());
            notice.actions.push((
                "reply",
                tr(self.locale, "notification.reply", "Responder").to_string(),
            ));
            self.notifications
                .custom_preview_tests
                .insert(notice.id.clone());
            self.show_test_notification(notice, false, _cx);
            return;
        }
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
        cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.notifications.show_test_notification");
        self.notifications
            .pending_tests
            .insert(notice.id.clone(), settings_needed);
        let id = notice.id.clone();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let custom_window = true;
        #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
        let custom_window = self.notifications.custom_preview_tests.contains(&notice.id);
        #[cfg(all(target_os = "macos", not(feature = "dev-profiling")))]
        let custom_window = false;
        if custom_window {
            self.notifications.test_notice_ids.insert(id.clone());
        }
        self.present_desktop_notice(notice, cx);
        if custom_window {
            self.schedule_desktop_notice_timeout(id, Duration::from_secs(7), cx);
        }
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
                self.close_desktop_notice(&id, cx);
            }
            let test_ids = self
                .notifications
                .test_notice_ids
                .iter()
                .cloned()
                .collect::<Vec<_>>();
            for id in test_ids {
                self.notifications.pending_tests.remove(&id);
                self.close_desktop_notice(&id, cx);
            }
            self.notifications.pending_reply_sends.clear();
            self.notifications.call = None;
            self.notifications.last_sound = None;
            self.notifications.generation = next_generation;
            self.update_notification_badge(false, cx);
        }
        if !authenticated {
            self.active_incoming_call = None;
            self.close_incoming_notification(cx);
            self.incoming_ringtone = None;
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
            self.hide_desktop_messages(cx);
        }
        self.notifications.quiet = quiet;

        let selected = self.chat.read(cx).selected_chat_id().to_owned();
        self.sync_call_notification(dnd, cx);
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
                (
                    String::new(),
                    tr(
                        self.locale,
                        "notification.messageSent",
                        "Enviou uma mensagem",
                    )
                    .to_string(),
                )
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
                    sender_name: Some(event.sender_name),
                    sender_id: event.sender_id,
                    preview_enabled: self.notifications.preferences.preview,
                    is_message: true,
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

    pub(super) fn sync_call_notification(&mut self, dnd: bool, cx: &mut Context<Self>) {
        self.sync_incoming_notification(dnd, cx);
        let _profile =
            crate::dev_profiling::profile_scope("ui.app.root.notifications.sync_call_notification");
        let incoming = self.active_incoming_call.clone().filter(|data| {
            !dnd && self.incoming_native_fallback_id.as_deref() == Some(data.call_id.as_str())
                && self.dismissed_incoming_id.as_deref() != Some(data.call_id.as_str())
        });
        if self
            .notifications
            .call
            .as_ref()
            .map(|(call, _)| call.as_str())
            == incoming.as_ref().map(|data| data.call_id.as_str())
        {
            return;
        }
        if let Some((_, id)) = self.notifications.call.take() {
            self.close_desktop_notice(&id, cx);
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
            self.close_desktop_notice(&evicted, cx);
        }
        self.notifications.call = Some((data.call_id.clone(), id.clone()));
        self.present_desktop_notice(
            Notice {
                id,
                title: if !self.notifications.preferences.preview {
                    tr(self.locale, "incoming.title", "Chamada recebida").to_string()
                } else if data.subject.is_empty() {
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
                sender_name: Some(data.caller_name.clone()),
                sender_id: None,
                preview_enabled: self.notifications.preferences.preview,
                is_message: false,
                sound: self.notifications.preferences.sound,
                call: true,
                actions,
            },
            cx,
        );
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
                self.close_desktop_notice(&id, cx);
            }
            if notice.sound {
                let now = Instant::now();
                notice.sound = self
                    .notifications
                    .last_sound
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(3));
                if notice.sound {
                    self.notifications.last_sound = Some(now);
                    if !notice.call {
                        crate::infrastructure::local::sound_cues::play(
                            crate::infrastructure::local::sound_cues::SoundCue::MessageReceived,
                            self.device_settings.speaker_id.clone(),
                        );
                        // Native cue already played; avoid a second OS default ding.
                        notice.sound = false;
                    }
                }
            }
            let id = notice.id.clone();
            let call = notice.call;
            self.present_desktop_notice(notice, cx);
            if !call {
                self.schedule_desktop_notice_timeout(id, Duration::from_secs(7), cx);
            }
        }
    }

    fn present_desktop_notice(&mut self, mut notice: Notice, _cx: &mut Context<Self>) {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if notice.is_message && !notice.preview_enabled {
            // The notification engine removes message content before deciding
            // between a custom surface and an OS-managed backend.
            let fallback_body = tr(
                self.locale,
                "notification.messageSent",
                "Enviou uma mensagem",
            );
            notice.sanitize_hidden_message_preview(&fallback_body);
        }
        #[cfg(target_os = "macos")]
        {
            #[cfg(feature = "dev-profiling")]
            if self.notifications.custom_preview_tests.contains(&notice.id) {
                self.open_custom_desktop_notice(notice, _cx);
                return;
            }
            self.notifications.desktop.show(notice);
        }

        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let resolution = crate::ui::windowing::notification_policy::resolve_system_position(
                _cx.compositor_name(),
            );
            #[cfg(debug_assertions)]
            tracing::info!(
                target: "superior_teams::notification",
                event = "backend_resolved",
                position = ?resolution.position,
                source = ?resolution.source,
                compositor = _cx.compositor_name(),
                backend = if resolution.position.is_system_managed() { "native" } else { "custom" },
            );
            if resolution.position.is_system_managed() {
                #[cfg(target_os = "linux")]
                if self.notifications.pending_tests.contains_key(&notice.id) {
                    self.notifications.native_test_ids.insert(notice.id.clone());
                }
                self.notifications.desktop.show(notice);
                return;
            }
            self.notifications
                .custom_fallback_notices
                .insert(notice.id.clone(), notice.clone());
            self.open_custom_desktop_notice(notice, _cx);
        }
    }

    fn close_desktop_notice(&mut self, id: &str, cx: &mut Context<Self>) {
        self.notifications.desktop.close(id);
        self.notifications.timeout_controls.remove(id);
        self.notifications.test_notice_ids.remove(id);
        #[cfg(target_os = "linux")]
        self.notifications.native_test_ids.remove(id);
        self.notifications.custom_fallback_notices.remove(id);
        self.close_custom_notification_window(id, cx);
    }

    fn schedule_desktop_notice_timeout(
        &mut self,
        id: String,
        duration: Duration,
        cx: &mut Context<Self>,
    ) {
        let (control, mut changes) = tokio::sync::watch::channel(false);
        self.notifications
            .timeout_controls
            .insert(id.clone(), control);
        cx.spawn(async move |root, cx| {
            let mut remaining = duration;
            loop {
                while *changes.borrow() {
                    if changes.changed().await.is_err() {
                        return;
                    }
                }
                let started = Instant::now();
                tokio::select! {
                    _ = cx.background_executor().timer(remaining) => {
                        let _ = root.update(cx, |root, cx| {
                            root.close_desktop_notice(&id, cx);
                            root.notifications.queue.release_slot(&id);
                            root.drain_desktop_notifications(cx);
                        });
                        return;
                    }
                    changed = changes.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        if *changes.borrow() {
                            remaining = remaining.saturating_sub(started.elapsed());
                        }
                    }
                }
            }
        })
        .detach();
    }

    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        all(target_os = "macos", feature = "dev-profiling")
    ))]
    fn close_custom_notification_window(&mut self, id: &str, cx: &mut Context<Self>) {
        self.window_open_requests
            .remove(&WindowOpenKey::Notification(id.to_owned()));
        let Some(window) = self.desktop_notification_windows.remove(id) else {
            return;
        };
        let delay = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            Duration::from_millis(150)
        };
        let _ = window.update(cx, |view, _, cx| view.set_closing(true, cx));
        cx.spawn(async move |_, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let _ = window.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    }

    #[cfg(all(target_os = "macos", not(feature = "dev-profiling")))]
    fn close_custom_notification_window(&mut self, _id: &str, _cx: &mut Context<Self>) {}

    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        all(target_os = "macos", feature = "dev-profiling")
    ))]
    fn open_custom_desktop_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        use crate::ui::windowing::notification_policy::resolve_system_position;
        #[cfg(target_os = "linux")]
        use gpui::WindowDecorations;
        use gpui::{WindowBounds, WindowOptions};

        let (width, height) = crate::ui::notifications::notification_window_size(&notice);
        let position = resolve_system_position(cx.compositor_name()).position;
        let display = cx
            .displays()
            .into_iter()
            .find(|display| Some(display.id()) == self.main_window_display_id)
            .or_else(|| cx.primary_display());
        let display_id = display.as_ref().map(|display| display.id());
        let visible = display
            .as_ref()
            .map(|display| display.visible_bounds())
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.))));
        let full_bounds = display
            .as_ref()
            .map(|display| display.bounds())
            .unwrap_or(visible);
        let stack_index = self.notifications.queue.visible_count().saturating_sub(1);
        let Some(bounds) = position.stacked_window_bounds(
            visible,
            size(px(width), px(height)),
            px(0.),
            stack_index,
            px(10.),
        ) else {
            self.notifications.desktop.show(notice);
            return;
        };
        let role = WindowRole::DesktopNotification;
        let options = |bounds| {
            let mut options = WindowOptions {
                display_id,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
                show: true,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            role.configure_options(&mut options);
            #[cfg(target_os = "linux")]
            {
                options.window_decorations = Some(WindowDecorations::Client);
            }
            options
        };
        let popup_options = options(bounds);

        #[cfg(target_os = "linux")]
        let (window_options, fallback_options) = {
            use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
            if crate::ui::windowing::notification_policy::compositor_uses_wayland(
                cx.compositor_name(),
            ) {
                let mut anchor = Anchor::empty();
                let (top_edge, right_edge, bottom_edge, left_edge) = position
                    .layer_shell_edges()
                    .unwrap_or((false, false, false, false));
                if top_edge {
                    anchor |= Anchor::TOP;
                }
                if right_edge {
                    anchor |= Anchor::RIGHT;
                }
                if bottom_edge {
                    anchor |= Anchor::BOTTOM;
                }
                if left_edge {
                    anchor |= Anchor::LEFT;
                }
                let safe_left = (visible.origin.x - full_bounds.origin.x).max(px(0.));
                let safe_top = (visible.origin.y - full_bounds.origin.y).max(px(0.));
                let safe_right = (full_bounds.origin.x + full_bounds.size.width
                    - visible.origin.x
                    - visible.size.width)
                    .max(px(0.));
                let safe_bottom = (full_bounds.origin.y + full_bounds.size.height
                    - visible.origin.y
                    - visible.size.height)
                    .max(px(0.));
                let stack_offset = px((height + 10.) * stack_index as f32);
                let zero = px(0.);
                let top = if top_edge {
                    safe_top + stack_offset
                } else {
                    zero
                };
                let right = if right_edge && !position.is_horizontally_centered() {
                    safe_right
                } else {
                    zero
                };
                let bottom = if bottom_edge {
                    safe_bottom + stack_offset
                } else {
                    zero
                };
                let left = if left_edge && !position.is_horizontally_centered() {
                    safe_left
                } else {
                    zero
                };
                let mut layer_options = options(bounds);
                layer_options.kind = gpui::WindowKind::LayerShell(LayerShellOptions {
                    namespace: "superior-teams-desktop-notification".into(),
                    layer: Layer::Overlay,
                    anchor,
                    margin: Some((top, right, bottom, left)),
                    keyboard_interactivity: KeyboardInteractivity::OnDemand,
                    ..Default::default()
                });
                // An ordinary XDG toplevel cannot honor our desktop policy.
                // A failure is reported to the notification engine for native
                // fallback instead of opening a centered or misleading window.
                (layer_options, None)
            } else {
                (popup_options, None)
            }
        };

        #[cfg(target_os = "windows")]
        let (window_options, fallback_options) = (popup_options, None);

        #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
        let (window_options, fallback_options) = (popup_options, None);

        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let avatar = self
            .notifications
            .queue
            .target(&notice.id)
            .and_then(|target| match target {
                Target::Message { chat_id, .. } => notice.sender_id.as_deref().and_then(|sender| {
                    self.chat
                        .read(cx)
                        .notification_sender_photo_source(chat_id, sender)
                }),
                Target::Call(_) => None,
            });
        #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
        let avatar = None;
        let locale = self.locale;
        let theme = self.theme;
        let sender = self.notifications.events.clone();
        let finish_sender = sender.clone();
        let finish_id = notice.id.clone();
        let build = move |window: &mut Window, app: &mut gpui::App| {
            role.configure_native(window, None, app);
            window.set_window_title("Superior Teams");
            let close_sender = sender.clone();
            let close_id = notice.id.clone();
            window.on_window_should_close(app, move |_, _| {
                let _ = close_sender.send(DesktopEvent::Closed(close_id.clone()));
                false
            });
            let notice = notice.clone();
            let avatar = avatar.clone();
            let sender = sender.clone();
            app.new(|cx| {
                DesktopNotificationView::new(notice, locale, theme, position, avatar, sender, cx)
            })
        };
        self.open_tracked_window_with_fallback(
            WindowOpenKey::Notification(finish_id.clone()),
            window_options,
            fallback_options,
            build,
            move |root, handle, _| {
                if let Some(handle) = handle {
                    root.desktop_notification_windows
                        .insert(finish_id.clone(), handle);
                    let _ = finish_sender.send(DesktopEvent::Shown(finish_id));
                } else {
                    let _ = finish_sender.send(DesktopEvent::CustomFailed(finish_id));
                }
            },
            cx,
        );
    }

    fn handle_desktop_notification(&mut self, event: DesktopEvent, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.handle_desktop_notification",
        );
        if let DesktopEvent::CustomFailed(id) = &event {
            #[cfg(debug_assertions)]
            tracing::warn!(
                target: "superior_teams::notification",
                event = "custom_backend_failed",
                fallback = "fastframe_native",
                reason = "custom_window_creation_or_positioning_failed",
            );
            if let Some(notice) = self.notifications.custom_fallback_notices.get(id).cloned() {
                #[cfg(target_os = "linux")]
                if crate::ui::windowing::notification_policy::compositor_uses_wayland(
                    cx.compositor_name(),
                ) {
                    let position =
                        crate::ui::windowing::notification_policy::resolve_system_position(
                            cx.compositor_name(),
                        )
                        .position;
                    let reply_placeholder = tr(
                        self.locale,
                        "notification.quickReplyPlaceholder",
                        "Envie uma resposta rápida",
                    );
                    if self
                        .notifications
                        .desktop
                        .show_xwayland_custom(
                            &notice,
                            position,
                            self.theme,
                            reply_placeholder.as_ref(),
                        )
                        .is_ok()
                    {
                        tracing::info!(
                            target: "superior_teams::notification",
                            event = "backend_resolved",
                            backend = "gtk4_xwayland",
                            position = ?position,
                            source = "desktop_policy",
                        );
                        return;
                    }
                }
                self.notifications.custom_fallback_notices.remove(id);
                self.show_native_notification_fallback(id, notice);
            } else {
                self.close_desktop_notice(id, cx);
                self.notifications.pending_tests.remove(id);
            }
            return;
        }
        if let DesktopEvent::CustomUnavailable(id) = &event {
            #[cfg(debug_assertions)]
            tracing::warn!(
                target: "superior_teams::notification",
                event = "custom_backend_unavailable",
                backend = "gtk4_xwayland",
                fallback = "fastframe_native",
            );
            if let Some(notice) = self.notifications.custom_fallback_notices.remove(id) {
                self.show_native_notification_fallback(id, notice);
            } else {
                self.close_desktop_notice(id, cx);
                self.notifications.pending_tests.remove(id);
            }
            return;
        }
        match &event {
            DesktopEvent::TimeoutPaused {
                id,
                paused: should_pause,
            } => {
                if let Some(control) = self.notifications.timeout_controls.get(id) {
                    let _ = control.send_if_modified(|current| {
                        if *current == *should_pause {
                            false
                        } else {
                            *current = *should_pause;
                            true
                        }
                    });
                }
                return;
            }
            DesktopEvent::Shown(id) => {
                if let Some(settings_needed) = self.notifications.pending_tests.remove(id) {
                    #[cfg(target_os = "linux")]
                    {
                        let _ = settings_needed;
                        let key = if self.notifications.native_test_ids.remove(id) {
                            "notification.testSentNative"
                        } else {
                            "notification.testSentLinux"
                        };
                        self.set_notification_test_feedback(
                            key,
                            if key == "notification.testSentNative" {
                                "O sistema aceitou a notificação. A apresentação depende das configurações do ambiente gráfico."
                            } else {
                                "A notificação personalizada foi exibida pelo Superior Teams."
                            },
                            false,
                            cx,
                        );
                        return;
                    }
                    #[cfg(target_os = "windows")]
                    {
                        let _ = settings_needed;
                        self.set_notification_test_feedback(
                            "notification.testSentCustom",
                            "A notificação de teste foi exibida pelo Superior Teams.",
                            false,
                            cx,
                        );
                        return;
                    }
                    #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
                    if self.notifications.custom_preview_tests.remove(id) {
                        let _ = settings_needed;
                        self.set_notification_test_feedback(
                            "notification.testSentCustom",
                            "A notificação de teste foi exibida pelo Superior Teams.",
                            false,
                            cx,
                        );
                        return;
                    }
                    #[cfg(target_os = "macos")]
                    {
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
            }
            DesktopEvent::Closed(id) => {
                if self.notifications.pending_tests.remove(id).is_some() {
                    self.close_desktop_notice(id, cx);
                    #[cfg(any(target_os = "windows", target_os = "linux"))]
                    {
                        self.set_notification_test_feedback(
                            "notification.testFailed",
                            "Não foi possível exibir a notificação de teste.",
                            false,
                            cx,
                        );
                        return;
                    }
                    #[cfg(all(target_os = "macos", feature = "dev-profiling"))]
                    if self.notifications.custom_preview_tests.remove(id) {
                        self.set_notification_test_feedback(
                            "notification.testFailed",
                            "Não foi possível exibir a notificação de teste.",
                            false,
                            cx,
                        );
                        return;
                    }
                    #[cfg(target_os = "macos")]
                    {
                        self.set_notification_test_feedback(
                            "notification.testFailed",
                            "O macOS não aceitou a notificação. Confira os Ajustes do Sistema e o modo Foco.",
                            true,
                            cx,
                        );
                        return;
                    }
                }
            }
            DesktopEvent::Action { id, .. } => {
                if self.notifications.pending_tests.remove(id).is_some() {
                    self.close_desktop_notice(id, cx);
                    return;
                }
            }
            DesktopEvent::CustomFailed(_) | DesktopEvent::CustomUnavailable(_) => {
                unreachable!("handled above")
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
                self.close_desktop_notice(&id, cx);
                self.drain_desktop_notifications(cx);
            }
            DesktopEvent::Action { id, action, reply } => {
                let Some(target) = self.notifications.queue.target(&id).cloned() else {
                    self.close_desktop_notice(&id, cx);
                    self.notifications.queue.remove(&id);
                    self.drain_desktop_notifications(cx);
                    return;
                };
                if action == "reply"
                    && let Target::Message { chat_id, .. } = &target
                {
                    let Some(text) = reply else {
                        self.close_desktop_notice(&id, cx);
                        self.notifications.queue.remove(&id);
                        self.drain_desktop_notifications(cx);
                        return;
                    };
                    let text: String = text.trim().chars().take(4000).collect();
                    if text.is_empty() {
                        if let Some(window) = self.desktop_notification_windows.get(&id) {
                            let _ =
                                window.update(cx, |view, _, cx| view.set_reply_sending(false, cx));
                        }
                        return;
                    }
                    if self
                        .notifications
                        .pending_reply_sends
                        .values()
                        .any(|pending| pending == &id)
                    {
                        return;
                    }
                    if let Some(window) = self.desktop_notification_windows.get(&id) {
                        let _ = window.update(cx, |view, _, cx| view.set_reply_sending(true, cx));
                    }
                    let client_message_id = format!("local:{}", uuid::Uuid::new_v4());
                    self.notifications
                        .pending_reply_sends
                        .insert(client_message_id.clone(), id.clone());
                    Pin::new(&mut self.backend).send_message(
                        chat_id.clone(),
                        text,
                        "[]".into(),
                        false,
                        client_message_id,
                    );
                    return;
                }
                self.close_desktop_notice(&id, cx);
                self.notifications.queue.remove(&id);
                match target {
                    Target::Message {
                        chat_id,
                        message_id,
                        title,
                    } => match action.as_str() {
                        "hide" => self.hide_desktop_messages(cx),
                        "read" => {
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
                                    self.handle_incoming_call_action(data.call_id, self.backend.rust().startup_generation.load(Ordering::Acquire), if action == "video" { crate::domain::incoming_call::IncomingCallAction::AcceptVideo } else { crate::domain::incoming_call::IncomingCallAction::AcceptAudio }, cx);
                                }
                                "decline" => {
                                    self.handle_incoming_call_action(
                                        data.call_id,
                                        self.backend
                                            .rust()
                                            .startup_generation
                                            .load(Ordering::Acquire),
                                        crate::domain::incoming_call::IncomingCallAction::Decline,
                                        cx,
                                    );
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
                            self.sync_call_notification(false, cx);
                            cx.notify();
                        }
                    }
                }
                self.drain_desktop_notifications(cx);
            }
            DesktopEvent::TimeoutPaused { .. } => {
                unreachable!("timeout pause events returned above")
            }
            DesktopEvent::CustomFailed(_) | DesktopEvent::CustomUnavailable(_) => {
                unreachable!("handled above")
            }
        }
        self.drain_desktop_notifications(cx);
    }

    fn show_native_notification_fallback(&mut self, id: &str, notice: Notice) {
        #[cfg(target_os = "linux")]
        if self.notifications.pending_tests.contains_key(id) {
            self.notifications.native_test_ids.insert(id.to_owned());
        }
        self.notifications.desktop.show(notice);
    }

    pub(super) fn handle_notification_reply_results(
        &mut self,
        updates: &[String],
        cx: &mut Context<Self>,
    ) {
        for update in updates {
            let Ok(result) = serde_json::from_str::<serde_json::Value>(update) else {
                continue;
            };
            let client_message_id = result
                .get("clientMessageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let Some(notification_id) = self
                .notifications
                .pending_reply_sends
                .remove(client_message_id)
            else {
                continue;
            };
            let failed = result
                .get("failed")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true)
                || result.get("message").is_none_or(serde_json::Value::is_null);
            if failed {
                let issue = result
                    .get("issue")
                    .and_then(serde_json::Value::as_str)
                    .map(|issue| format_backend_issue(self.locale, issue))
                    .and_then(non_empty)
                    .unwrap_or_else(|| {
                        tr(
                            self.locale,
                            "notification.replyFailed",
                            "Não foi possível enviar. Tente novamente.",
                        )
                        .to_string()
                    });
                if let Some(window) = self.desktop_notification_windows.get(&notification_id) {
                    let _ = window.update(cx, |view, _, cx| view.set_reply_error(issue, cx));
                }
                continue;
            }

            if let Some(Target::Message { chat_id, .. }) =
                self.notifications.queue.target(&notification_id).cloned()
            {
                self.close_desktop_notice(&notification_id, cx);
                self.notifications.queue.remove(&notification_id);
                Pin::new(&mut self.backend).mark_chat_read_from_list(chat_id.clone());
                self.clear_chat_notifications(&chat_id, cx);
                self.drain_desktop_notifications(cx);
            } else {
                self.close_desktop_notice(&notification_id, cx);
            }
        }
    }

    pub(super) fn shutdown_desktop_notifications(&mut self, cx: &mut Context<Self>) {
        self.close_incoming_notification(cx);
        self.incoming_ringtone = None;
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.shutdown_desktop_notifications",
        );
        for id in self.notifications.queue.reset() {
            self.close_desktop_notice(&id, cx);
        }
        self.update_notification_badge(false, cx);
    }

    pub(super) fn hide_desktop_messages(&mut self, cx: &mut Context<Self>) {
        for id in self.notifications.queue.clear_messages() {
            self.close_desktop_notice(&id, cx);
        }
    }

    pub(super) fn close_stale_desktop_notices(&mut self, cx: &mut Context<Self>) {
        let test_ids = self
            .notifications
            .test_notice_ids
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        for id in test_ids {
            self.notifications.pending_tests.remove(&id);
            self.close_desktop_notice(&id, cx);
        }
        if let Some((_, id)) = self.notifications.call.take() {
            self.notifications.queue.remove(&id);
            self.close_desktop_notice(&id, cx);
        }
    }

    pub(super) fn clear_chat_notifications(&mut self, chat: &str, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.app.root.notifications.clear_chat_notifications",
        );
        let before = self.notifications.queue.badge();
        for id in self.notifications.queue.read_chat(chat) {
            self.close_desktop_notice(&id, cx);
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
