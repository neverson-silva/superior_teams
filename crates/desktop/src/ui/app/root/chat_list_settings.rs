use super::*;

impl AppRoot {
    pub(super) fn load_chat_list_settings_for_session(
        &mut self,
        startup_generation: u64,
        cx: &mut Context<Self>,
    ) {
        let auth = self.backend.rust().auth.clone();
        let revision = self.chat_list_settings_revision.clone();
        let expected_revision = revision.load(Ordering::Acquire);
        let root = cx.entity().downgrade();
        let runtime = crate::app_backend::runtime_handle().clone();
        cx.spawn(async move |_, cx| {
            let settings = runtime
                .spawn(async move {
                    crate::infrastructure::remote::teams::StartupData::new(auth)
                        .load_chat_list_section_visibility()
                        .await
                })
                .await;
            let _ = root.update(cx, |this, cx| {
                if this
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    != startup_generation
                    || this.chat_list_settings_revision.load(Ordering::Acquire) != expected_revision
                {
                    return;
                }
                let Ok(Ok(settings)) = settings else {
                    return;
                };
                this.apply_chat_list_section_visibility(
                    settings.muted.unwrap_or(false),
                    settings.meeting.unwrap_or(false),
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn change_chat_list_section_visibility(
        &mut self,
        section: crate::ui::navigation::ChatListSectionSetting,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let previous = (self.show_muted_chats, self.show_meeting_chats);
        let mut desired = previous;
        match section {
            crate::ui::navigation::ChatListSectionSetting::MutedChats => desired.0 = visible,
            crate::ui::navigation::ChatListSectionSetting::MeetingChats => desired.1 = visible,
        }
        self.apply_chat_list_section_visibility(desired.0, desired.1, cx);
        let revision = self
            .chat_list_settings_revision
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        if self.backend.rust().auth_state != AUTHENTICATED {
            return;
        }

        let auth = self.backend.rust().auth.clone();
        let startup_generation = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let write_lock = self.chat_list_settings_write.clone();
        let root = cx.entity().downgrade();
        let runtime = crate::app_backend::runtime_handle().clone();
        cx.spawn(async move |_, cx| {
            let outcome = runtime
                .spawn(async move {
                    let _write = write_lock.lock().await;
                    let result =
                        crate::infrastructure::remote::teams::StartupData::new(auth.clone())
                            .save_chat_list_section_visibility(desired.0, desired.1)
                            .await;
                    if result.is_ok() {
                        return (true, None);
                    }
                    let server_value = crate::infrastructure::remote::teams::StartupData::new(auth)
                        .load_chat_list_section_visibility()
                        .await
                        .ok();
                    (false, server_value)
                })
                .await;
            let (saved, server_value) = outcome.unwrap_or((false, None));
            if saved {
                return;
            }
            let _ = root.update(cx, |this, cx| {
                if this
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    != startup_generation
                    || this.chat_list_settings_revision.load(Ordering::Acquire) != revision
                {
                    return;
                }
                let restored = server_value
                    .map(|settings| {
                        (
                            settings.muted.unwrap_or(false),
                            settings.meeting.unwrap_or(false),
                        )
                    })
                    .unwrap_or(previous);
                this.apply_chat_list_section_visibility(restored.0, restored.1, cx);
                this.open_service_info(
                    tr(
                        this.locale,
                        "chat-list.settingsSyncIssue",
                        "Não foi possível salvar essas preferências na sua conta do Teams.",
                    )
                    .to_string(),
                    cx,
                );
            });
        })
        .detach();
    }

    fn apply_chat_list_section_visibility(
        &mut self,
        show_muted_chats: bool,
        show_meeting_chats: bool,
        cx: &mut Context<Self>,
    ) {
        self.show_muted_chats = show_muted_chats;
        self.show_meeting_chats = show_meeting_chats;
        save_chat_list_section_visibility(show_muted_chats, show_meeting_chats);
        self.chat.update(cx, |view, cx| {
            view.set_chat_list_section_visibility(show_muted_chats, show_meeting_chats, cx);
        });
        self.account_menu.update(cx, |view, cx| {
            view.set_chat_list_section_visibility(show_muted_chats, show_meeting_chats, cx);
        });
    }
}
