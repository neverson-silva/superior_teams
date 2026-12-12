use super::*;

impl AppRoot {
    pub(super) fn handle_user_profile_dialog(
        &mut self,
        intent: UserProfileDialogIntent,
        cx: &mut Context<Self>,
    ) {
        match intent {
            UserProfileDialogIntent::RetryRequested => {
                if !self.active_chat_profile_id.is_empty() {
                    Pin::new(&mut self.backend)
                        .load_chat_user_profile(self.active_chat_profile_id.clone());
                }
            }
            UserProfileDialogIntent::ConversationRequested { chat_title } => {
                self.open_conversation_title(&chat_title, cx);
            }
        }
    }

    pub(super) fn handle_chat(&mut self, action: ChatAction, cx: &mut Context<Self>) {
        match action {
            ChatAction::OpenChat { chat_id, .. } => {
                self.cancel_conversation_message_search();
                if self.backend.rust().auth_state == AUTHENTICATED && !chat_id.starts_with("local:")
                {
                    Pin::new(&mut self.backend).select_chat(chat_id)
                }
                self.sync_local_rail_badges(cx);
            }
            ChatAction::SearchMessages {
                chat_id,
                query,
                offset,
                filters,
                revision,
            } => self
                .request_conversation_message_search(chat_id, query, offset, filters, revision, cx),
            ChatAction::CancelMessageSearch => self.cancel_conversation_message_search(),
            ChatAction::OpenMessageResult {
                chat_id,
                message_id,
            } => {
                self.open_message_result(chat_id, message_id, None, cx);
            }
            ChatAction::StartCall { chat_id, video: _ } => {
                let title = self
                    .chat_catalog
                    .find(&chat_id)
                    .map(|conversation| conversation.title.clone())
                    .unwrap_or_else(|| "Reunião instantânea".into());
                self.begin_instant_meeting(title, cx);
            }
            ChatAction::JoinMeeting { title } => {
                self.begin_instant_meeting(title, cx);
            }
            ChatAction::JoinLiveMeeting {
                thread_id,
                title,
                join_url,
            } => {
                let effective_url = if !join_url.trim().is_empty() {
                    join_url
                } else {
                    format!(
                        "https://teams.microsoft.com/l/meetup-join/{}/0",
                        percent_encoding::utf8_percent_encode(
                            &thread_id,
                            percent_encoding::NON_ALPHANUMERIC
                        )
                    )
                };
                self.open_prejoin_for_realtime_meeting(
                    title,
                    effective_url,
                    self.meeting_camera_enabled,
                    cx,
                );
            }
            ChatAction::OpenCalendar => {
                self.page = NavigationTarget::Calendar;
                self.request_calendar_range(0, cx);
            }
            ChatAction::ScheduleMeeting => {
                self.page = NavigationTarget::Calendar;
                self.request_calendar_range(0, cx);
                self.schedule_dialog.update(cx, |view, cx| {
                    view.open_for_new();
                    cx.notify();
                });
            }
            ChatAction::SendMessage {
                chat_id,
                client_message_id,
                body,
                mentions,
                important,
                attachment,
            } => {
                if attachment.is_some() && !mentions.is_empty() {
                    self.chat.update(cx, |view, cx| {
                        view.set_message_issue(
                            Some("Envie menções e arquivos em mensagens separadas.".into()),
                            cx,
                        );
                    });
                    return;
                }
                let mentions_json =
                    serde_json::to_string(&mentions).unwrap_or_else(|_| "[]".into());
                if let Some(attachment) = attachment {
                    let file_url = url::Url::parse(&attachment.path)
                        .ok()
                        .filter(|url| url.scheme() == "file")
                        .or_else(|| url::Url::from_file_path(&attachment.path).ok());
                    let Some(file_url) = file_url else {
                        self.chat.update(cx, |view, cx| {
                            view.set_message_issue(
                                Some("Não foi possível acessar o arquivo selecionado.".into()),
                                cx,
                            );
                        });
                        return;
                    };
                    let file_url = file_url.to_string();
                    match attachment.kind {
                        ChatAttachmentKind::Image => Pin::new(&mut self.backend)
                            .send_image_message(
                                chat_id,
                                body,
                                file_url,
                                important,
                                client_message_id,
                            ),
                        ChatAttachmentKind::File => Pin::new(&mut self.backend).send_file_message(
                            chat_id,
                            body,
                            file_url,
                            important,
                            client_message_id,
                        ),
                    }
                } else {
                    Pin::new(&mut self.backend).send_message(
                        chat_id,
                        body,
                        mentions_json,
                        important,
                        client_message_id,
                    );
                }
            }
            ChatAction::LoadOlderMessages {
                chat_id,
                before_created_at,
                before_message_id,
            } => Pin::new(&mut self.backend).load_older_messages(
                chat_id,
                before_created_at,
                before_message_id,
            ),
            ChatAction::LoadNewerMessages {
                chat_id,
                after_created_at,
                after_message_id,
            } => Pin::new(&mut self.backend).load_newer_messages(
                chat_id,
                after_created_at,
                after_message_id,
            ),
            ChatAction::LoadUnreadStates { chat_ids } => {
                let chat_ids_json =
                    serde_json::to_string(&chat_ids).unwrap_or_else(|_| "[]".into());
                Pin::new(&mut self.backend).load_chat_unread_states(chat_ids_json);
            }
            ChatAction::LoadMore => Pin::new(&mut self.backend).load_more_chats(),
            ChatAction::ChatListWidthChanged(width) => self.sync_chat_list_width(width, cx),
            ChatAction::OpenMembers { chat_id } => {
                self.pending_members_chat_id = chat_id.clone();
                Pin::new(&mut self.backend).load_chat_members(chat_id)
            }
            ChatAction::RequestGroupAvatarMembers { chat_id } => {
                Pin::new(&mut self.backend).load_chat_avatar_members(chat_id)
            }
            ChatAction::CreateSection { title } => {
                let payload = serde_json::json!({"kind":"create","name":title}).to_string();
                Pin::new(&mut self.backend).change_chat_sections(payload);
            }
            ChatAction::MoveToSection {
                chat_id,
                section_id,
            } => {
                let payload =
                    serde_json::json!({"kind":"moveChat","chatId":chat_id,"sectionId":section_id})
                        .to_string();
                Pin::new(&mut self.backend).change_chat_sections(payload);
            }
            ChatAction::MoveSection {
                section_id,
                target_id,
            } => {
                let payload = serde_json::json!({
                    "kind": "moveSection",
                    "sectionId": section_id,
                    "targetId": target_id,
                })
                .to_string();
                Pin::new(&mut self.backend).change_chat_sections(payload);
            }
            ChatAction::RenameSection { section_id, name } => {
                let payload = serde_json::json!({
                    "kind": "rename",
                    "sectionId": section_id,
                    "name": name,
                })
                .to_string();
                Pin::new(&mut self.backend).change_chat_sections(payload);
            }
            ChatAction::DeleteSection { section_id } => {
                let payload = serde_json::json!({
                    "kind": "delete",
                    "sectionId": section_id,
                })
                .to_string();
                Pin::new(&mut self.backend).change_chat_sections(payload);
            }
            ChatAction::MuteChat { chat_id, muted } => {
                Pin::new(&mut self.backend).set_chat_muted(chat_id, muted);
            }
            ChatAction::SearchConversation { .. } => {}
            ChatAction::DismissProfileHover { chat_id } => {
                self.chat
                    .update(cx, |view, cx| view.dismiss_profile_hover_for(&chat_id, cx));
            }
            ChatAction::LoadProfileHoverDetails { user_id } => {
                Pin::new(&mut self.backend).load_profile_hover_details(user_id);
            }
            ChatAction::OpenProfile {
                user_id,
                display_name,
            } => {
                self.chat
                    .update(cx, |view, cx| view.dismiss_profile_hover(cx));
                self.active_chat_profile_id = user_id.clone();
                if self.backend.rust().auth_state == AUTHENTICATED {
                    self.profile_dialog.update(cx, |view, cx| {
                        view.display_name = display_name.clone();
                        view.initials = initials(&display_name);
                        view.chat_title = display_name.clone();
                        view.photo = None;
                        view.presence.clear();
                        view.dialog_presence_text.clear();
                        view.email.clear();
                        view.department.clear();
                        view.job_title.clear();
                        view.loading = true;
                        view.issue = None;
                        view.open(cx);
                    });
                    Pin::new(&mut self.backend).load_chat_user_profile(user_id);
                } else {
                    self.profile_dialog.update(cx, |view, cx| {
                        view.display_name = display_name.clone();
                        view.initials = initials(&display_name);
                        view.chat_title = display_name.clone();
                        view.photo = None;
                        view.presence.clear();
                        view.dialog_presence_text.clear();
                        view.job_title.clear();
                        view.department.clear();
                        view.email.clear();
                        view.loading = false;
                        view.issue = None;
                        view.open(cx);
                    });
                }
            }
            ChatAction::OpenExternalUrl { url } => {
                let safe = url::Url::parse(&url).is_ok_and(|parsed| {
                    matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some()
                });
                if safe {
                    cx.open_url(&url);
                } else {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "message-content.openLinkFailed",
                            "Não foi possível abrir este link.",
                        )
                        .to_string(),
                    );
                }
            }
            ChatAction::OpenSharedFile { .. } => {}
            ChatAction::OpenAttachmentPreview { request } => {
                self.message_attachment_preview_dialog
                    .update(cx, |dialog, cx| dialog.open(request, cx));
            }
            ChatAction::LoadMessageImage { request, retry } => {
                if retry {
                    Pin::new(&mut self.backend).retry_message_image(
                        request.chat_id,
                        request.message_id,
                        request.source_kind,
                        request.source_value,
                    );
                } else {
                    Pin::new(&mut self.backend).load_message_image(
                        request.chat_id,
                        request.message_id,
                        request.source_kind,
                        request.source_value,
                    );
                }
            }
            ChatAction::OpenConversationTab { .. } => {}
            ChatAction::OpenDetachedChat { chat_id, title } => {
                self.open_detached_chat(chat_id, title, cx);
            }
            ChatAction::OpenWorkflows { .. } => {
                let message = tr(
                    self.locale,
                    "chat-context.workflows",
                    "Definir fluxos de trabalho",
                );
                self.open_service_info(message.to_string(), cx);
            }
            ChatAction::CopyChatLink { .. } => {
                let message = tr(self.locale, "chat-context.copyLink", "Copiar link").to_string();
                self.chat
                    .update(cx, |view, cx| view.set_notice(message, cx));
            }
            ChatAction::AttachFile { kind } => {
                let (prompt, kind) = match kind {
                    ChatAttachmentKind::Image => {
                        ("Selecionar imagem para enviar", ChatAttachmentKind::Image)
                    }
                    ChatAttachmentKind::File => {
                        ("Selecionar arquivo para enviar", ChatAttachmentKind::File)
                    }
                };
                let receiver = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(prompt.into()),
                });
                let root = cx.weak_entity();
                cx.spawn(
                    async move |_: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        let selection = receiver.await;
                        let selected_path = selection
                            .ok()
                            .and_then(Result::ok)
                            .flatten()
                            .and_then(|paths| paths.into_iter().next());
                        let _ = root.update(&mut *cx, move |root, cx| {
                            let Some(path) = selected_path else { return };
                            if kind == ChatAttachmentKind::Image
                                && !path
                                    .extension()
                                    .and_then(|extension| extension.to_str())
                                    .is_some_and(|extension| {
                                        matches!(
                                            extension.to_ascii_lowercase().as_str(),
                                            "png" | "jpg" | "jpeg" | "gif" | "webp"
                                        )
                                    })
                            {
                                root.chat.update(cx, |view, cx| {
                                    view.set_message_issue(
                                        Some(
                                            "Selecione um arquivo de imagem PNG, JPG, GIF ou WebP."
                                                .into(),
                                        ),
                                        cx,
                                    );
                                });
                                return;
                            }
                            let Some(file_url) = url::Url::from_file_path(&path).ok() else {
                                return;
                            };
                            let name = path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("arquivo")
                                .to_owned();
                            let attachment = ChatAttachment {
                                name,
                                path: file_url.to_string(),
                                kind,
                            };
                            root.chat.update(cx, |view, cx| {
                                view.set_attachment_data(Some(attachment), cx)
                            });
                        });
                    },
                )
                .detach();
            }
            ChatAction::HideChat { chat_id } => {
                Pin::new(&mut self.backend).hide_chat(chat_id);
                self.sync_local_rail_badges(cx);
            }
            ChatAction::MarkRead { .. } | ChatAction::MarkUnread { .. } => {
                self.sync_local_rail_badges(cx);
            }
            ChatAction::AddReaction {
                chat_id,
                message_id,
                reaction,
                remove,
                revision,
            } => Pin::new(&mut self.backend)
                .change_message_reaction(chat_id, message_id, reaction, remove, revision),
            ChatAction::RememberReaction { reaction } => save_reaction_recent(&reaction),
            ChatAction::RemoveHistory { .. } => {}
        }
    }

    pub(super) fn open_conversation_title(
        &mut self,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (auth_state, selected_chat_id) = {
            let rust = self.backend.rust();
            (rust.auth_state, rust.selected_chat_id.clone())
        };
        let chat_id = self
            .chat_catalog
            .find_by_title(title)
            .map(|row| row.chat_id.clone())?;
        if auth_state != AUTHENTICATED || chat_id.starts_with("local:") {
            return None;
        }
        self.page = NavigationTarget::Chat;
        self.search_results_visible = false;
        self.rail.update(cx, |view, cx| {
            view.set_page(NavigationTarget::Chat, cx);
        });
        if selected_chat_id != chat_id {
            self.chat.update(cx, |view, cx| {
                view.mark_opened_chat_read(&chat_id);
                cx.notify();
            });
            Pin::new(&mut self.backend).select_chat(chat_id.clone());
        }
        Some(chat_id)
    }

    pub(super) fn open_detached_chat(
        &mut self,
        chat_id: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let session = self.detached_chat_session_key();
        self.sync_detached_chat_session(session, cx);
        if self.backend.rust().auth_state == AUTHENTICATED {
            self.open_service_info(
                "A janela de conversa destacada ainda não está ligada à sessão autenticada.",
                cx,
            );
            cx.notify();
            return;
        }
        let Some(conversation) = self
            .chat_catalog
            .find(&chat_id)
            .or_else(|| self.chat_catalog.find_by_title(&title))
            .cloned()
        else {
            return;
        };
        let chat_id = conversation.chat_id.clone();
        if let Some(window) = self.detached_chat_windows.get(&chat_id) {
            if window
                .handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return;
            }
            self.detached_chat_windows.remove(&chat_id);
        }

        let title = conversation.title.clone();
        let initials = conversation.initials.clone();
        let tint = conversation.tint;
        let group = conversation.group;
        let theme = self.theme;
        let locale = self.locale;
        let weak_root = cx.weak_entity();
        let intent_sender = self.intent_sender.clone();
        let detached_chat_id = chat_id.clone();
        let chat_id_for_view = chat_id.clone();
        let initial_typing_preview = self.chat.read(cx).typing_preview_for_chat_id(&chat_id);
        let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(840.), px(680.)), cx));
        let mut policy = WindowChromePolicy::current();
        policy.window_title = "Superior Teams — Conversa";
        let mut options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(500.), px(360.))),
            ..Default::default()
        };
        policy.configure_window_options(&mut options);
        // Detached chat renders its own conversation header, not window
        // controls. Preserve the Linux compositor titlebar for moving/closing.
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(gpui::WindowDecorations::Server);
        }
        self.open_tracked_window(
            WindowOpenKey::DetachedChat(detached_chat_id.clone()),
            options,
            move |window, cx| {
                let window_id = window.window_handle().window_id();
                let chat_id_for_intent = chat_id.clone();
                let preview_sender = intent_sender.clone();
                let preview_chat_id = chat_id_for_intent.clone();
                let preview_dialog = cx.new(|_| {
                    let mut dialog = MessageAttachmentPreviewDialog::new(theme, locale);
                    dialog.set_intent_handler(move |intent| match intent {
                        MessageAttachmentPreviewDialogIntent::Download { name, path } => {
                            let _ = preview_sender.send(AppIntent::DetachedChat {
                                chat_id: preview_chat_id.clone(),
                                intent: DetachedChatWindowEvent {
                                    window_id,
                                    intent: ChatConversationWindowIntent::AttachmentDownload {
                                        name,
                                        path,
                                    },
                                },
                            });
                        }
                    });
                    dialog
                });
                cx.new(|_| {
                    let mut view =
                        ChatConversationWindow::new(theme, locale, chat_id_for_view, title.clone());
                    view.set_preview_dialog(preview_dialog);
                    view.set_chat_identity(title, initials, tint, group);
                    view.typing_preview = initial_typing_preview;
                    view.set_action_handler(move |intent, cx| {
                        let message_added =
                            matches!(&intent, ChatConversationWindowIntent::MessageAdded(_));
                        let event = AppIntent::DetachedChat {
                            chat_id: chat_id_for_intent.clone(),
                            intent: DetachedChatWindowEvent { window_id, intent },
                        };
                        if message_added {
                            // Save a local send before the window can close.
                            let _ = weak_root.update(cx, |root, cx| {
                                if root.allows_application_intent(&event) {
                                    root.handle_intent(event, cx);
                                }
                            });
                        } else {
                            let _ = intent_sender.send(event);
                        }
                    });
                    view
                })
            },
            move |root, handle, cx| {
                if root.detached_chat_session_key() != session {
                    if let Some(handle) = handle {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                }
                if let Some(handle) = handle {
                    let messages = root.chat.read_with(cx, |view, _| {
                        view.active_message_window(&detached_chat_id).to_vec()
                    });
                    let media_json = root.backend.rust().message_media_json.clone();
                    if handle
                        .update(cx, |view, _, cx| {
                            view.set_theme_locale(root.theme, root.locale, cx);
                            view.set_message_media_json(media_json, cx);
                            view.replace_messages(messages, cx);
                        })
                        .is_err()
                    {
                        return;
                    }
                    let weak_root = cx.weak_entity();
                    let window_id = handle.window_id();
                    let closed_chat_id = detached_chat_id.clone();
                    let on_close = cx.on_window_closed(move |cx, closed_id| {
                        if closed_id == window_id {
                            let _ = weak_root.update(cx, |root, _| {
                                if root
                                    .detached_chat_windows
                                    .get(&closed_chat_id)
                                    .is_some_and(|entry| entry.handle.window_id() == closed_id)
                                {
                                    root.detached_chat_windows.remove(&closed_chat_id);
                                }
                            });
                        }
                    });
                    root.detached_chat_windows.insert(
                        detached_chat_id,
                        DetachedChatWindow {
                            handle,
                            _on_close: on_close,
                        },
                    );
                } else {
                    root.open_service_info(
                        tr(
                            locale,
                            "chat-screen.chatWindowFailed",
                            "Não foi possível abrir outra janela de conversa.",
                        )
                        .to_string(),
                        cx,
                    );
                }
            },
            cx,
        );
    }

    pub(super) fn handle_detached_chat(
        &mut self,
        chat_id: String,
        event: DetachedChatWindowEvent,
        cx: &mut Context<Self>,
    ) {
        if self.detached_chat_session != Some(self.detached_chat_session_key())
            || !self
                .detached_chat_windows
                .get(&chat_id)
                .is_some_and(|entry| entry.handle.window_id() == event.window_id)
        {
            return;
        }
        match event.intent {
            ChatConversationWindowIntent::MessageAdded(message) => {
                self.chat.update(cx, |view, cx| {
                    view.accept_detached_messages(&chat_id, message, cx);
                });
            }
            ChatConversationWindowIntent::OpenExternalUrl { url } => {
                self.handle_chat(ChatAction::OpenExternalUrl { url }, cx);
            }
            ChatConversationWindowIntent::OpenAttachmentPreview { request } => {
                self.message_attachment_preview_dialog
                    .update(cx, |dialog, cx| dialog.open(request, cx));
            }
            ChatConversationWindowIntent::LoadMessageImage { request, retry } => {
                self.handle_chat(ChatAction::LoadMessageImage { request, retry }, cx);
            }
            ChatConversationWindowIntent::AttachmentDownload { .. } => {}
            ChatConversationWindowIntent::OpenProfile {
                user_id,
                display_name,
            } => self.handle_chat(
                ChatAction::OpenProfile {
                    user_id,
                    display_name,
                },
                cx,
            ),
        }
    }

    fn detached_chat_session_key(&self) -> (u64, i32) {
        let backend = self.backend.rust();
        (
            backend.startup_generation.load(Ordering::Acquire),
            backend.auth_state,
        )
    }

    pub(super) fn sync_detached_chat_session(
        &mut self,
        session: (u64, i32),
        cx: &mut Context<Self>,
    ) {
        if self.detached_chat_session.replace(session) == Some(session) {
            return;
        }
        self.window_open_requests
            .retain(|key, _| !matches!(key, WindowOpenKey::DetachedChat(_)));
        for (_, entry) in self.detached_chat_windows.drain() {
            let DetachedChatWindow { handle, _on_close } = entry;
            drop(_on_close);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
}
