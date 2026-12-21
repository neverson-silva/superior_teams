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
            UserProfileDialogIntent::QuickMessageRequested {
                conversation_id,
                message,
            } => self.handle_chat(
                ChatAction::SendQuickMessage {
                    conversation_id,
                    message,
                },
                cx,
            ),
            UserProfileDialogIntent::StartCallRequested {
                conversation_id,
                video,
            } => self.handle_chat(
                ChatAction::StartCall {
                    chat_id: conversation_id,
                    video,
                },
                cx,
            ),
        }
    }

    pub(super) fn handle_chat(&mut self, action: ChatAction, cx: &mut Context<Self>) {
        match action {
            ChatAction::OpenNewChat => {
                self.chat.update(cx, |view, cx| view.open_new_chat(cx));
            }
            ChatAction::OpenChat { chat_id, .. } => {
                self.clear_chat_notifications(&chat_id, cx);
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
            ChatAction::StartCall { chat_id, video } => {
                let expected_generation = self
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire);
                let call_url = Pin::new(&mut self.backend).start_chat_call_url(chat_id, video);
                cx.spawn(async move |root, cx| {
                    let result = call_url.await;
                    let _ = root.update(cx, |root, cx| {
                        let backend = root.backend.rust();
                        if backend.startup_generation.load(Ordering::Acquire) != expected_generation
                            || backend.auth_state != AUTHENTICATED
                        {
                            return;
                        }
                        match result {
                            Ok(url) => {
                                let safe = url::Url::parse(&url).is_ok_and(|parsed| {
                                    parsed.scheme() == "https"
                                        && parsed.host_str() == Some("teams.microsoft.com")
                                        && parsed.path() == "/l/call/0/0"
                                });
                                if safe {
                                    cx.open_url(&url);
                                } else {
                                    root.service_notice = Some(
                                        tr(
                                            root.locale,
                                            "calls.openingMeetingError",
                                            "Não foi possível iniciar a chamada.",
                                        )
                                        .to_string(),
                                    );
                                }
                            }
                            Err(_) => {
                                root.service_notice = Some(
                                    tr(
                                        root.locale,
                                        "calls.openingMeetingError",
                                        "Não foi possível iniciar a chamada.",
                                    )
                                    .to_string(),
                                );
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ChatAction::JoinMeeting { title } => {
                self.begin_instant_meeting(title, cx);
            }
            ChatAction::JoinMeetingInput { value, passcode } => {
                match crate::application::meeting_join::parse_meeting_invitation_input(
                    &value, &passcode,
                ) {
                    Ok(invitation) => {
                        let title = tr(self.locale, "calls.joinMeetingTitle", "Entrar na reunião")
                            .to_string();
                        self.open_prejoin_for_realtime_meeting(
                            title,
                            invitation.join_url,
                            self.meeting_camera_enabled,
                            cx,
                        );
                        self.meeting_data_json = invitation.meeting_data_json;
                        self.service_notice = None;
                    }
                    Err(_) => {
                        self.service_notice = Some(
                            tr(
                                self.locale,
                                "calls.meetingInputInvalid",
                                "Informe um link de reunião do Teams ou um ID válido.",
                            )
                            .to_string(),
                        );
                        cx.notify();
                    }
                }
            }
            ChatAction::LoadCallHistory => {
                Pin::new(&mut self.backend).load_call_history();
                self.request_calendar_range(0, cx);
            }
            ChatAction::CallBack { peer_id } => {
                let chat_id = self
                    .chat_catalog
                    .models()
                    .iter()
                    .find(|conversation| {
                        !conversation.group
                            && !conversation.meeting
                            && !conversation.is_team_channel
                            && crate::domain::message::same_user(&conversation.profile_id, &peer_id)
                    })
                    .map(|conversation| conversation.chat_id.clone());
                if let Some(chat_id) = chat_id {
                    self.handle_chat(
                        ChatAction::StartCall {
                            chat_id,
                            video: false,
                        },
                        cx,
                    );
                } else {
                    self.service_notice = Some(
                        tr(
                            self.locale,
                            "calls.callbackUnavailable",
                            "Não foi encontrada uma conversa com este contato para retornar a chamada.",
                        )
                        .to_string(),
                    );
                    cx.notify();
                }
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
            ChatAction::LoadPinnedMessages { chat_id } => {
                Pin::new(&mut self.backend).load_chat_pins(chat_id);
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
                custom_emojis,
                mentions,
                important,
                attachments,
                quote,
                format_markdown,
                snippets,
            } => {
                let locale = self.locale;
                if !attachments.is_empty() && !custom_emojis.is_empty() {
                    self.chat.update(cx, |view, cx| {
                        view.set_message_issue(
                            Some(
                                tr(
                                    locale,
                                    "message-composer.customEmojiWithAttachment",
                                    "Envie os emojis personalizados da organização sem anexos nesta mensagem.",
                                )
                                .to_string(),
                            ),
                            cx,
                        );
                    });
                    return;
                }
                if !attachments.is_empty() && !mentions.is_empty() {
                    self.chat.update(cx, |view, cx| {
                        view.set_message_issue(
                            Some(
                                tr(
                                    locale,
                                    "chat.errors.mentionsAndAttachmentsSeparate",
                                    "Envie menções e arquivos em mensagens separadas.",
                                )
                                .to_string(),
                            ),
                            cx,
                        );
                    });
                    return;
                }
                let mentions_json =
                    serde_json::to_string(&mentions).unwrap_or_else(|_| "[]".into());
                let quote_block =
                    quote.map(
                        |quote| crate::domain::message_content::OutgoingBlock::Quote {
                            message_id: quote.message_id,
                            sender_name: quote.sender_name,
                            time: quote.time,
                            preview: quote.preview,
                        },
                    );
                if !attachments.is_empty() {
                    if let Some(image) = attachments
                        .first()
                        .filter(|attachment| attachment.kind == ChatAttachmentKind::Image)
                    {
                        if attachments.len() != 1 {
                            self.chat.update(cx, |view, cx| {
                                view.set_message_issue(
                                    Some(
                                        tr(
                                            locale,
                                            "chat.errors.imagesAndAttachmentsSeparate",
                                            "Envie imagens e arquivos em mensagens separadas.",
                                        )
                                        .to_string(),
                                    ),
                                    cx,
                                );
                            });
                            return;
                        }
                        let file_url = url::Url::parse(&image.path)
                            .ok()
                            .filter(|url| url.scheme() == "file")
                            .or_else(|| url::Url::from_file_path(&image.path).ok());
                        let Some(file_url) = file_url else {
                            self.chat.update(cx, |view, cx| {
                                view.set_message_issue(
                                    Some(
                                        tr(
                                            locale,
                                            "chat.errors.selectedFileUnavailable",
                                            "Não foi possível acessar o arquivo selecionado.",
                                        )
                                        .to_string(),
                                    ),
                                    cx,
                                );
                            });
                            return;
                        };
                        Pin::new(&mut self.backend).send_image_message(
                            chat_id,
                            body,
                            file_url.to_string(),
                            important,
                            client_message_id,
                            quote_block,
                        );
                        return;
                    }
                    let mut file_blocks = Vec::with_capacity(attachments.len() + 2);
                    if let Some(quote) = quote_block {
                        file_blocks.push(quote);
                    }
                    if !body.is_empty() {
                        file_blocks.push(crate::domain::message_content::OutgoingBlock::Text {
                            text: body,
                            mentions: Vec::new(),
                            custom_emojis: Vec::new(),
                            format_markdown,
                        });
                    }
                    for snippet in &snippets {
                        file_blocks.push(crate::domain::message_content::OutgoingBlock::Code {
                            language: snippet.language.clone(),
                            code: snippet.code.clone(),
                        });
                    }
                    for attachment in attachments {
                        let file_url = url::Url::parse(&attachment.path)
                            .ok()
                            .filter(|url| url.scheme() == "file")
                            .or_else(|| url::Url::from_file_path(&attachment.path).ok());
                        let Some(file_url) = file_url else {
                            self.chat.update(cx, |view, cx| {
                                view.set_message_issue(
                                    Some(
                                        tr(
                                            locale,
                                            "chat.errors.selectedFileUnavailable",
                                            "Não foi possível acessar o arquivo selecionado.",
                                        )
                                        .to_string(),
                                    ),
                                    cx,
                                );
                            });
                            return;
                        };
                        file_blocks.push(crate::domain::message_content::OutgoingBlock::File {
                            path: file_url.to_string(),
                            name: attachment.name,
                        });
                    }
                    let blocks_json =
                        serde_json::to_string(&file_blocks).unwrap_or_else(|_| "[]".into());
                    let shared_progress = Arc::new(std::sync::Mutex::new(None));
                    let callback_progress = Arc::clone(&shared_progress);
                    let progress: crate::application::message_remote::MessageUploadProgress =
                        Arc::new(move |index, loaded, total| {
                            if let Ok(mut current) = callback_progress.lock() {
                                *current = Some((index, loaded, total));
                            }
                        });
                    let chat = self.chat.downgrade();
                    let progress_client_message_id = client_message_id.clone();
                    cx.spawn(async move |_, cx| {
                        loop {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(100))
                                .await;
                            let snapshot = shared_progress
                                .lock()
                                .ok()
                                .and_then(|mut current| current.take());
                            let Some((index, loaded, total)) = snapshot else {
                                continue;
                            };
                            if index == usize::MAX {
                                break;
                            }
                            let client_message_id = progress_client_message_id.clone();
                            let _ = chat.update(cx, |view, cx| {
                                view.set_attachment_upload_progress(
                                    &client_message_id,
                                    index,
                                    loaded,
                                    total,
                                    cx,
                                );
                            });
                        }
                    })
                    .detach();
                    Pin::new(&mut self.backend).send_rich_message_with_progress(
                        chat_id,
                        blocks_json,
                        important,
                        client_message_id,
                        progress,
                    );
                } else if quote_block.is_some()
                    || !custom_emojis.is_empty()
                    || format_markdown
                    || !snippets.is_empty()
                {
                    let mut blocks = quote_block.into_iter().collect::<Vec<_>>();
                    if !body.is_empty() || !mentions.is_empty() || !custom_emojis.is_empty() {
                        blocks.push(crate::domain::message_content::OutgoingBlock::Text {
                            text: body,
                            mentions: mentions
                                .into_iter()
                                .map(|mention| crate::domain::message_content::OutgoingMention {
                                    start: mention.start,
                                    length: mention.length,
                                    user_id: mention.user_id,
                                })
                                .collect(),
                            custom_emojis: custom_emojis
                                .into_iter()
                                .map(|emoji| {
                                    use base64::Engine as _;
                                    crate::domain::message_content::OutgoingCustomEmoji {
                                        id: emoji.id,
                                        display_name: emoji.display_name,
                                        content_type: emoji.content_type,
                                        content_base64: base64::engine::general_purpose::STANDARD
                                            .encode(emoji.content_bytes),
                                    }
                                })
                                .collect(),
                            format_markdown,
                        });
                    }
                    for snippet in snippets {
                        blocks.push(crate::domain::message_content::OutgoingBlock::Code {
                            language: snippet.language,
                            code: snippet.code,
                        });
                    }
                    let blocks_json =
                        serde_json::to_string(&blocks).unwrap_or_else(|_| "[]".into());
                    Pin::new(&mut self.backend).send_rich_message(
                        chat_id,
                        blocks_json,
                        important,
                        client_message_id,
                    );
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
            ChatAction::AttachClipboardImage { bytes, extension } => {
                let chat = self.chat.downgrade();
                let locale = self.locale;
                cx.spawn(async move |_, cx| {
                    let path = cx
                        .background_executor()
                        .spawn(async move {
                            let directory = std::env::temp_dir().join("superior-teams-composer");
                            std::fs::create_dir_all(&directory)?;
                            let path = directory.join(format!(
                                "clipboard-{}.{}",
                                uuid::Uuid::new_v4(),
                                extension
                            ));
                            std::fs::write(&path, bytes)?;
                            Ok::<_, std::io::Error>(path)
                        })
                        .await;
                    let _ = chat.update(cx, |view, cx| match path {
                        Ok(path) => {
                            if let Ok(file_url) = url::Url::from_file_path(&path) {
                                view.set_attachment_data(
                                    Some(ChatAttachment {
                                        name: path
                                            .file_name()
                                            .and_then(|name| name.to_str())
                                            .unwrap_or("imagem-colada")
                                            .to_owned(),
                                        path: file_url.to_string(),
                                        kind: ChatAttachmentKind::Image,
                                    }),
                                    cx,
                                );
                            }
                        }
                        Err(_) => view.set_message_issue(
                            Some(
                                tr(
                                    locale,
                                    "chat.errors.clipboardImageFailed",
                                    "Não foi possível preparar a imagem colada.",
                                )
                                .to_string(),
                            ),
                            cx,
                        ),
                    });
                })
                .detach();
            }
            ChatAction::CancelMessageUpload { client_message_id } => {
                Pin::new(&mut self.backend).cancel_message_upload(client_message_id);
            }
            ChatAction::SaveComposerDraft {
                chat_id,
                payload_json,
            } => {
                let database = self.backend.rust().database.clone();
                cx.spawn(async move |_, _| {
                    let database = database.lock().await.clone();
                    if let Some(database) = database
                        && let Err(error) =
                            database.save_composer_draft(chat_id, payload_json).await
                    {
                        eprintln!("[composer-draft] unable to persist local draft: {error}");
                    }
                })
                .detach();
            }
            ChatAction::LoadComposerDraft {
                chat_id,
                selection_generation,
                draft_revision,
            } => {
                let database = self.backend.rust().database.clone();
                let chat = self.chat.downgrade();
                cx.spawn(async move |_, cx| {
                    let database = database.lock().await.clone();
                    let Some(database) = database else { return };
                    let Ok(payload_json) = database.load_composer_draft(chat_id.clone()).await
                    else {
                        return;
                    };
                    let _ = chat.update(cx, |view, cx| {
                        view.apply_persisted_composer_draft(
                            &chat_id,
                            selection_generation,
                            draft_revision,
                            payload_json.as_deref(),
                            cx,
                        );
                    });
                })
                .detach();
            }
            ChatAction::LoadComposerDrafts => {
                let database = self.backend.rust().database.clone();
                let chat = self.chat.downgrade();
                cx.spawn(async move |_, cx| {
                    let database = database.lock().await.clone();
                    let Some(database) = database else { return };
                    let Ok(drafts) = database.load_all_composer_drafts().await else {
                        return;
                    };
                    let _ = chat.update(cx, |view, cx| {
                        view.apply_persisted_composer_drafts(drafts, cx);
                    });
                })
                .detach();
            }
            ChatAction::ScheduleMessage {
                chat_id,
                body,
                send_at_ms,
                display_name,
                draft_revision,
            } => {
                let auth = self.backend.rust().auth.clone();
                let runtime = crate::app_backend::runtime_handle().clone();
                let chat = self.chat.downgrade();
                let chat_id_for_result = chat_id.clone();
                cx.spawn(async move |_, cx| {
                    let result = super::await_tokio_task(runtime.spawn(async move {
                        crate::infrastructure::remote::teams::StartupData::new(auth)
                            .schedule_chat_message(&chat_id, &body, send_at_ms, &display_name)
                            .await
                            .map_err(|error| error.ui_issue_json())
                    }))
                    .await
                    .unwrap_or_else(|_| Err(crate::errors::ui_issue_json("generic")));
                    let _ = chat.update(cx, |view, cx| {
                        view.finish_scheduled_send(
                            &chat_id_for_result,
                            draft_revision,
                            send_at_ms,
                            result,
                            cx,
                        );
                    });
                })
                .detach();
            }
            ChatAction::SearchComposerMedia {
                query,
                language,
                kind,
                revision,
            } => {
                self.composer_media_search_tasks.remove(&kind);
                let auth = self.backend.rust().auth.clone();
                let runtime = crate::app_backend::runtime_handle().clone();
                let chat = self.chat.downgrade();
                let query_for_search = query.clone();
                let task = cx.spawn(async move |root, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(280))
                        .await;
                    let query_is_current = chat
                        .update(cx, |view, _| {
                            view.composer_media_search_is_current(kind, &query, revision)
                        })
                        .unwrap_or(false);
                    if !query_is_current {
                        return;
                    }
                    let result = super::await_tokio_task(runtime.spawn(async move {
                        crate::infrastructure::remote::teams::StartupData::new(auth)
                            .search_composer_media(&query_for_search, &language, kind)
                            .await
                            .map_err(|error| error.ui_issue_json())
                    }))
                    .await
                    .unwrap_or_else(|_| Err(crate::errors::ui_issue_json("generic")));
                    let _ = root.update(cx, |root, cx| {
                        let current = root.chat.update(cx, |view, _| {
                            view.composer_media_search_is_current(kind, &query, revision)
                        });
                        if current {
                            root.chat.update(cx, |view, cx| {
                                view.set_composer_media_search_result(
                                    kind, &query, revision, result, cx,
                                );
                            });
                            root.composer_media_search_tasks.remove(&kind);
                        }
                    });
                });
                self.composer_media_search_tasks.insert(kind, task);
            }
            ChatAction::LoadOrganizationCustomEmojis { revision } => {
                let auth = self.backend.rust().auth.clone();
                let runtime = crate::app_backend::runtime_handle().clone();
                let chat = self.chat.downgrade();
                cx.spawn(async move |_, cx| {
                    let result = super::await_tokio_task(runtime.spawn(async move {
                        crate::infrastructure::remote::teams::StartupData::new(auth)
                            .organization_custom_emojis()
                            .await
                            .map_err(|error| error.ui_issue_json())
                    }))
                    .await
                    .unwrap_or_else(|_| Err(crate::errors::ui_issue_json("generic")));
                    let _ = chat.update(cx, |view, cx| {
                        view.set_composer_organization_custom_emojis(revision, result, cx);
                    });
                })
                .detach();
            }
            ChatAction::CancelComposerMediaSearch { kind } => {
                if let Some(kind) = kind {
                    self.composer_media_search_tasks.remove(&kind);
                } else {
                    self.composer_media_search_tasks.clear();
                }
            }
            ChatAction::ChangeMessage {
                chat_id,
                message_id,
                body,
            } => Pin::new(&mut self.backend).change_message(chat_id, message_id, body),
            ChatAction::DiscardUncertainMessage {
                chat_id,
                message_id,
            } => {
                let engine_slot = self.backend.rust().message_engine.clone();
                let ui_dispatcher = self.backend.ui_dispatcher();
                let chat = self.chat.downgrade();
                let result_chat_id = chat_id.clone();
                let result_message_id = message_id.clone();
                cx.spawn(async move |_, cx| {
                    let engine = engine_slot.lock().await.clone();
                    let result = match engine {
                        Some(engine) => {
                            match engine
                                .discard_uncertain_outgoing_message(
                                    chat_id.clone(),
                                    message_id.clone(),
                                )
                                .await
                            {
                                Ok(()) => {
                                    if let Ok(Some(conversation)) =
                                        engine.cached_chat(chat_id).await
                                    {
                                        let updates = crate::startup_data::conversations_json(
                                            std::slice::from_ref(&conversation),
                                        );
                                        let _ = ui_dispatcher.queue(move |mut backend| {
                                            backend.as_mut().set_chat_sync_updates_json(updates);
                                        });
                                    }
                                    Ok(())
                                }
                                Err(error) => Err(error.ui_issue_json()),
                            }
                        }
                        None => Err(crate::errors::ui_issue_json("auth_required")),
                    };
                    let _ = chat.update(cx, |view, cx| {
                        view.finish_uncertain_message_discard(
                            &result_chat_id,
                            &result_message_id,
                            result,
                            cx,
                        );
                    });
                })
                .detach();
            }
            ChatAction::TranslateMessage {
                chat_id,
                message_id,
                target_language,
            } => Pin::new(&mut self.backend).translate_chat_message(
                chat_id,
                message_id,
                target_language,
            ),
            ChatAction::AskChatAssistant { chat_id, prompt } => Pin::new(&mut self.backend)
                .ask_chat_assistant(chat_id, prompt, self.locale.code().to_owned()),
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
            ChatAction::WarmProjectedChatlist { chat_ids } => {
                Pin::new(&mut self.backend).sync_projected_chatlist_rows(chat_ids);
            }
            ChatAction::LoadMore => Pin::new(&mut self.backend).load_more_chats(),
            ChatAction::ChatListWidthChanged(width) => self.sync_chat_list_width(width, cx),
            ChatAction::OpenMembers { chat_id } => {
                self.pending_members_chat_id = chat_id.clone();
                Pin::new(&mut self.backend).load_chat_members(chat_id)
            }
            ChatAction::RequestChatAvatarMembers { chat_id } => {
                Pin::new(&mut self.backend).load_chat_avatar_members(chat_id)
            }
            ChatAction::RequestMessageSenderProfiles { chat_id, members } => {
                Pin::new(&mut self.backend).load_message_sender_profiles(chat_id, members)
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
            ChatAction::SetSectionExpanded {
                section_id,
                expanded,
            } => {
                let section_id = match section_id.as_str() {
                    "system:muted-chats" => Some("t~u~MutedChats".to_owned()),
                    "system:meeting-chats" => Some("t~u~MeetingChats".to_owned()),
                    id if id.starts_with("system:") => None,
                    _ => Some(section_id),
                };
                let Some(section_id) = section_id else {
                    return;
                };
                let payload = serde_json::json!({
                    "kind": "setExpanded",
                    "sectionId": section_id,
                    "expanded": expanded,
                })
                .to_string();
                Pin::new(&mut self.backend).change_chat_sections(payload);
            }
            ChatAction::SetChatListSectionVisibility { section, visible } => {
                self.change_chat_list_section_visibility(section, visible, cx);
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
                self.chat.update(cx, |view, cx| {
                    view.set_chat_muted_optimistically(&chat_id, muted, cx);
                });
                Pin::new(&mut self.backend).set_chat_muted(chat_id, muted);
            }
            ChatAction::SetChatHistoryOffline {
                chat_id,
                keep_offline,
            } => {
                Pin::new(&mut self.backend).set_chat_history_offline(chat_id, keep_offline);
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
                let cached_profile = self.chat.read(cx).cached_profile_for_user(&user_id);
                self.active_chat_profile_id = user_id.clone();
                let authenticated = self.backend.rust().auth_state == AUTHENTICATED;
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
                    view.status_message.clear();
                    view.out_of_office_message.clear();
                    view.out_of_office = false;
                    view.work_location.clear();
                    view.last_seen_text.clear();
                    view.working_hours_text.clear();
                    view.local_time.clear();
                    view.local_time_label.clear();
                    view.manager_name.clear();
                    view.manager_title.clear();
                    view.direct_reports.clear();
                    view.quick_message_conversation_id.clear();
                    view.loading = authenticated;
                    view.issue = None;
                    if let Some(profile) = &cached_profile {
                        view.apply_cached_profile(profile, cx);
                    }
                    view.open(cx);
                });
                if authenticated {
                    Pin::new(&mut self.backend).load_chat_user_profile(user_id);
                    Pin::new(&mut self.backend)
                        .load_profile_hover_details(self.active_chat_profile_id.clone());
                }
            }
            ChatAction::SendQuickMessage {
                conversation_id,
                message,
            } => {
                if !conversation_id.trim().is_empty() && !message.trim().is_empty() {
                    Pin::new(&mut self.backend).send_message(
                        conversation_id,
                        message,
                        "[]".to_owned(),
                        false,
                        uuid::Uuid::new_v4().to_string(),
                    );
                }
            }
            ChatAction::EmailProfile { email } => {
                if email.contains('@') && !email.chars().any(char::is_whitespace) {
                    cx.open_url(&format!("mailto:{email}"));
                }
            }
            ChatAction::CopyProfileEmail { email } => {
                if email.contains('@') && !email.chars().any(char::is_whitespace) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(email));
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
                    ChatAttachmentKind::Image => (
                        tr(
                            self.locale,
                            "chat.attachments.selectImage",
                            "Selecionar imagem para enviar",
                        ),
                        ChatAttachmentKind::Image,
                    ),
                    ChatAttachmentKind::File => (
                        tr(
                            self.locale,
                            "chat.attachments.selectFile",
                            "Selecionar arquivo para enviar",
                        ),
                        ChatAttachmentKind::File,
                    ),
                };
                let receiver = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: kind == ChatAttachmentKind::File,
                    prompt: Some(prompt.into()),
                });
                let root = cx.weak_entity();
                let locale = self.locale;
                cx.spawn(
                    async move |_: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                        let selection = receiver.await;
                        let selected_paths = selection
                            .ok()
                            .and_then(Result::ok)
                            .flatten()
                            .unwrap_or_default();
                        let _ = root.update(&mut *cx, move |root, cx| {
                            for path in selected_paths {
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
                                                tr(
                                                    locale,
                                                    "chat.errors.invalidImageType",
                                                    "Selecione um arquivo de imagem PNG, JPG, GIF ou WebP.",
                                                )
                                                .to_string(),
                                            ),
                                            cx,
                                        );
                                    });
                                    continue;
                                }
                                let Some(file_url) = url::Url::from_file_path(&path).ok() else {
                                    continue;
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
                            }
                        });
                    },
                )
                .detach();
            }
            ChatAction::HideChat { chat_id } => {
                self.clear_chat_notifications(&chat_id, cx);
                Pin::new(&mut self.backend).hide_chat(chat_id);
                self.sync_local_rail_badges(cx);
            }
            ChatAction::MarkRead { chat_id } => {
                self.clear_chat_notifications(&chat_id, cx);
                Pin::new(&mut self.backend).mark_chat_read_from_list(chat_id);
                self.sync_local_rail_badges(cx);
            }
            ChatAction::MarkUnread { chat_id } => {
                Pin::new(&mut self.backend).mark_chat_unread_for_list(chat_id);
                self.sync_local_rail_badges(cx);
            }
            ChatAction::OpenTeamChannel {
                team_id,
                channel_id,
            } => {
                self.page = NavigationTarget::Teams;
                self.search_results_visible = false;
                self.rail.update(cx, |view, cx| {
                    view.set_page(NavigationTarget::Teams, cx);
                });
                self.teams.update(cx, |view, cx| {
                    view.set_selected_team_channel_ids(Some(&team_id), Some(&channel_id), cx);
                });
                self.load_selected_team_channel(cx);
            }
            ChatAction::SetTeamHidden { team_id, hidden } => {
                let mut hidden_team_ids = load_preferences()
                    .hidden_team_ids
                    .into_iter()
                    .collect::<HashSet<_>>();
                if hidden {
                    hidden_team_ids.insert(team_id);
                } else {
                    hidden_team_ids.remove(&team_id);
                }
                save_hidden_team_ids(hidden_team_ids);
            }
            ChatAction::SearchNewChatPeople { query, revision } => {
                let auth = self.backend.rust().auth.clone();
                let runtime = crate::app_backend::runtime_handle().clone();
                let chat = self.chat.downgrade();
                let locale = self.locale;
                let people_search_failed = tr(
                    locale,
                    "chat.errors.peopleDirectorySearchFailed",
                    "Não foi possível pesquisar pessoas no diretório.",
                )
                .to_string();
                let people_search_failed_for_remote = people_search_failed.clone();
                let query_for_search = query.clone();
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    let result = super::await_tokio_task(runtime.spawn(async move {
                        crate::infrastructure::remote::teams::StartupData::new(auth)
                            .search_directory_people(&query_for_search)
                            .await
                            .map_err(|_| people_search_failed_for_remote)
                    }))
                    .await
                    .unwrap_or_else(|_| Err(people_search_failed));
                    let _ = chat.update(cx, |view, cx| {
                        view.set_new_chat_people_result(&query, revision, result, cx);
                    });
                })
                .detach();
            }
            ChatAction::StartChatConversation {
                recipients,
                topic,
                open_in_window,
            } => {
                if open_in_window {
                    let recipient = recipients.first().cloned();
                    self.pending_detached_chat_person = (recipients.len() == 1)
                        .then(|| {
                            recipient.map(|recipient| {
                                (
                                    recipient,
                                    self.backend
                                        .rust()
                                        .startup_generation
                                        .load(Ordering::Acquire),
                                )
                            })
                        })
                        .flatten();
                }
                let recipients_json =
                    serde_json::to_string(&recipients).unwrap_or_else(|_| "[]".into());
                Pin::new(&mut self.backend).start_chat_conversation(
                    recipients_json,
                    topic,
                    !open_in_window,
                );
            }
            ChatAction::RestoreHiddenChat { chat_id } => {
                Pin::new(&mut self.backend).restore_chat_from_hidden(chat_id);
            }
            ChatAction::LeaveGroupChat { chat_id } => {
                Pin::new(&mut self.backend).leave_group_from_list(chat_id);
            }
            ChatAction::AddReaction {
                chat_id,
                message_id,
                reaction,
                remove,
                revision,
            } => Pin::new(&mut self.backend)
                .change_message_reaction(chat_id, message_id, reaction, remove, revision),
            ChatAction::InvokeAdaptiveCard {
                chat_id,
                message_id,
                card_index,
                action,
                inputs,
                trigger,
            } => {
                let engine_slot = self.backend.rust().message_engine.clone();
                let request = crate::domain::card_interaction::CardInvokeRequest {
                    card_index,
                    action,
                    inputs,
                    trigger,
                };
                let result_chat_id = chat_id.clone();
                let result_message_id = message_id.clone();
                let locale = self.locale;
                cx.spawn(async move |root, cx| {
                    let engine = engine_slot.lock().await.clone();
                    let result = match engine {
                        Some(engine) => {
                            engine
                                .invoke_adaptive_card_action(chat_id, message_id, request)
                                .await
                        }
                        None => Err(crate::errors::AppError::new(
                            "chat_engine_unavailable",
                            tr(
                                locale,
                                "chat.errors.conversationUnavailable",
                                "A conversa não está disponível no momento.",
                            )
                            .to_string(),
                        )),
                    };
                    let _ = root.update(cx, |root, cx| {
                        root.chat.update(cx, |view, cx| {
                            view.finish_adaptive_card_action(
                                result_chat_id,
                                result_message_id,
                                card_index,
                                result,
                                cx,
                            );
                        });
                    });
                })
                .detach();
            }
            ChatAction::DismissAdaptiveCardTask {
                chat_id,
                message_id,
                card_index,
            } => {
                let engine_slot = self.backend.rust().message_engine.clone();
                cx.spawn(async move |_root, _cx| {
                    if let Some(engine) = engine_slot.lock().await.clone() {
                        engine
                            .close_adaptive_card_task(chat_id, message_id, card_index)
                            .await;
                    }
                })
                .detach();
            }
            ChatAction::SearchAdaptiveCardChoices {
                chat_id,
                message_id,
                card_index,
                input_id,
                query,
            } => {
                let engine_slot = self.backend.rust().message_engine.clone();
                let chat = self.chat.downgrade();
                let locale = self.locale;
                cx.spawn(async move |root, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(280))
                        .await;
                    let still_current = chat
                        .update(cx, |view, _| {
                            view.card_choice_query_is_current(
                                &chat_id,
                                &message_id,
                                card_index,
                                &input_id,
                                &query,
                            )
                        })
                        .unwrap_or(false);
                    if !still_current {
                        return;
                    }
                    let engine = engine_slot.lock().await.clone();
                    let result = match engine {
                        Some(engine) => {
                            engine
                                .search_adaptive_card_choices(
                                    chat_id.clone(),
                                    message_id.clone(),
                                    card_index,
                                    input_id.clone(),
                                    query.clone(),
                                )
                                .await
                        }
                        None => Err(crate::errors::AppError::new(
                            "chat_engine_unavailable",
                            tr(
                                locale,
                                "chat.errors.conversationUnavailable",
                                "A conversa não está disponível no momento.",
                            )
                            .to_string(),
                        )),
                    };
                    let _ = root.update(cx, |root, cx| {
                        root.chat.update(cx, |view, cx| {
                            view.finish_adaptive_card_choice_search(
                                chat_id, message_id, card_index, input_id, query, result, cx,
                            );
                        });
                    });
                })
                .detach();
            }
            ChatAction::RememberReaction { reaction } => {
                let account_id = self.authenticated_account_id.clone();
                if account_id.is_empty() {
                    return;
                }
                let database = self.backend.rust().database.clone();
                cx.spawn(async move |root, cx| {
                    let database = database.lock().await.clone();
                    let Some(database) = database else { return };
                    let Ok(recent) = database
                        .remember_rich_media_emoji(account_id.clone(), reaction)
                        .await
                    else {
                        return;
                    };
                    let _ = root.update(cx, |root, cx| {
                        if root.authenticated_account_id == account_id {
                            root.chat.update(cx, |view, cx| {
                                view.set_recent_reactions(recent, cx);
                            });
                        }
                    });
                })
                .detach();
            }
            ChatAction::RememberSticker { sticker_id } => {
                let account_id = self.authenticated_account_id.clone();
                if account_id.is_empty() {
                    return;
                }
                let database = self.backend.rust().database.clone();
                cx.spawn(async move |root, cx| {
                    let database = database.lock().await.clone();
                    let Some(database) = database else { return };
                    let Ok(recent) = database
                        .remember_rich_media_sticker(account_id.clone(), sticker_id)
                        .await
                    else {
                        return;
                    };
                    let _ = root.update(cx, |root, cx| {
                        if root.authenticated_account_id == account_id {
                            root.chat.update(cx, |view, cx| {
                                view.set_recent_sticker_ids(recent, cx);
                            });
                        }
                    });
                })
                .detach();
            }
            ChatAction::RemoveHistory { .. } => {}
        }
    }

    pub(super) fn load_selected_team_channel(&mut self, cx: &mut Context<Self>) {
        let selected = self.teams.read_with(cx, |view, _| {
            Some((
                view.selected_team_id()?.to_owned(),
                view.selected_channel_id()?.to_owned(),
                view.selected_channel_name()?.to_owned(),
            ))
        });
        let Some((team_id, channel_id, channel_name)) = selected else {
            return;
        };
        self.chat.update(cx, |view, cx| {
            view.set_selected_team_channel_ids(Some(&team_id), Some(&channel_id), cx);
        });
        Pin::new(&mut self.backend).load_channel_post_threads(
            team_id.clone(),
            channel_id.clone(),
            channel_name,
            uuid::Uuid::new_v4().to_string(),
        );
        Pin::new(&mut self.backend).load_channel_tabs(
            team_id,
            channel_id,
            uuid::Uuid::new_v4().to_string(),
        );
    }

    pub(super) fn open_conversation_title(
        &mut self,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let chat_id = self
            .chat_catalog
            .find_by_title(title)
            .map(|row| row.chat_id.clone())?;
        self.open_conversation_id(&chat_id, cx).then_some(chat_id)
    }

    pub(super) fn open_conversation_id(&mut self, chat_id: &str, cx: &mut Context<Self>) -> bool {
        let chat_id = chat_id.trim();
        if chat_id.is_empty()
            || chat_id.len() > 512
            || chat_id.starts_with("local:")
            || chat_id.chars().any(char::is_control)
            || self.backend.rust().auth_state != AUTHENTICATED
        {
            return false;
        }
        let selected_chat_id = self.backend.rust().selected_chat_id.clone();
        self.page = NavigationTarget::Chat;
        self.search_results_visible = false;
        self.rail.update(cx, |view, cx| {
            view.set_page(NavigationTarget::Chat, cx);
        });
        self.chat.update(cx, |view, cx| {
            view.set_selected_chat(Some(chat_id.to_owned()));
            if view.selected_chat_id() == chat_id {
                view.mark_opened_chat_read(chat_id);
            }
            cx.notify();
        });
        self.clear_chat_notifications(chat_id, cx);
        if selected_chat_id != chat_id {
            Pin::new(&mut self.backend).select_chat(chat_id.to_owned());
        }
        true
    }

    pub(super) fn open_commander_person(
        &mut self,
        user_id: String,
        display_name: String,
        conversation_title: String,
        cx: &mut Context<Self>,
    ) {
        self.cancel_commander_suggestions();
        if self.backend.rust().auth_state != AUTHENTICATED {
            return;
        }
        let user_id = user_id.trim().to_owned();
        let person_key = normalized_chat_user_id(&user_id);
        let direct_chats = || {
            self.chat_catalog.models().iter().filter(|conversation| {
                !conversation.group && !conversation.meeting && !conversation.is_team_channel
            })
        };
        if let Some(chat_id) = direct_chats()
            .find(|conversation| {
                !person_key.is_empty()
                    && normalized_chat_user_id(&conversation.profile_id) == person_key
            })
            .map(|conversation| conversation.chat_id.clone())
        {
            self.open_conversation_id(&chat_id, cx);
            return;
        }
        if user_id.is_empty() || user_id.len() > 512 || user_id.chars().any(char::is_control) {
            let mut matches = direct_chats().filter(|chat| chat.title == conversation_title);
            if !conversation_title.trim().is_empty()
                && let Some(chat_id) = matches.next().map(|chat| chat.chat_id.clone())
                && matches.next().is_none()
            {
                self.open_conversation_id(&chat_id, cx);
            }
            return;
        }
        self.page = NavigationTarget::Chat;
        self.search_results_visible = false;
        self.rail
            .update(cx, |view, cx| view.set_page(NavigationTarget::Chat, cx));
        self.chat.update(cx, |view, cx| {
            view.set_selected_chat(None);
            cx.notify();
        });
        let recipients = serde_json::to_string(&[user_id]).unwrap_or_else(|_| "[]".into());
        let topic = (!display_name.trim().is_empty()).then_some(display_name);
        Pin::new(&mut self.backend).start_chat_conversation(recipients, topic, true);
    }

    pub(super) fn open_detached_chat(
        &mut self,
        chat_id: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let session = self.detached_chat_session_key();
        self.sync_detached_chat_session(session, cx);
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
        let emoji_skin_tone = self.appearance_settings.emoji_skin_tone;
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
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some(title.clone().into());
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
                cx.new(|view_cx| {
                    let mut view =
                        ChatConversationWindow::new(theme, locale, chat_id_for_view, title.clone());
                    view.set_emoji_skin_tone(emoji_skin_tone, view_cx);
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
                            // Queue the send before the conversation window can close.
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
                        detached_chat_id.clone(),
                        DetachedChatWindow {
                            handle,
                            _on_close: on_close,
                        },
                    );
                    if root.backend.rust().auth_state == AUTHENTICATED {
                        root.load_detached_chat_messages(detached_chat_id, session, cx);
                    }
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
                if self.backend.rust().auth_state == AUTHENTICATED {
                    self.send_detached_chat_message(chat_id, message, cx);
                } else {
                    self.chat.update(cx, |view, cx| {
                        view.accept_detached_messages(&chat_id, message, cx);
                    });
                }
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

    fn load_detached_chat_messages(
        &mut self,
        chat_id: String,
        session: (u64, i32),
        cx: &mut Context<Self>,
    ) {
        let engine_slot = self.backend.rust().message_engine.clone();
        let locale = self.locale;
        let Some(runtime) = crate::app_backend::TOKIO_HANDLE.get().cloned() else {
            return;
        };
        let chat_id_for_task = chat_id.clone();
        let task = runtime.spawn(async move {
            match engine_slot.lock().await.clone() {
                Some(engine) => engine.sync_chat(chat_id_for_task).await,
                None => Err(crate::errors::AppError::new(
                    "chat_engine_unavailable",
                    "A sessão de mensagens não está disponível.",
                )),
            }
        });
        cx.spawn(async move |root, cx| {
            let result = match task.await {
                Ok(result) => result,
                Err(_) => Err(crate::errors::AppError::new(
                    "chat_engine_unavailable",
                    "A sessão de mensagens não está disponível.",
                )),
            };
            let _ = root.update(cx, |root, cx| {
                if root.detached_chat_session != Some(session) {
                    return;
                }
                let Some(entry) = root.detached_chat_windows.get(&chat_id) else {
                    return;
                };
                match result {
                    Ok(page) => {
                        let json = crate::infrastructure::remote::teams::messages_json(&page.items);
                        let messages = super::projection_chat::project_messages(&json);
                        let _ = entry.handle.update(cx, |view, _, cx| {
                            view.replace_messages(messages, cx);
                            view.set_conversation_issue(String::new(), cx);
                        });
                    }
                    Err(_) => {
                        let issue = tr(
                            locale,
                            "chat-screen.detachedMessagesUnavailable",
                            "Não foi possível carregar as mensagens desta conversa.",
                        );
                        let _ = entry.handle.update(cx, |view, _, cx| {
                            view.set_conversation_issue(issue.to_string(), cx);
                        });
                    }
                }
            });
        })
        .detach();
    }

    fn send_detached_chat_message(
        &mut self,
        chat_id: String,
        message: ChatMessage,
        cx: &mut Context<Self>,
    ) {
        let engine_slot = self.backend.rust().message_engine.clone();
        let session = self.detached_chat_session_key();
        let locale = self.locale;
        let client_message_id = uuid::Uuid::new_v4().to_string();
        let Some(runtime) = crate::app_backend::TOKIO_HANDLE.get().cloned() else {
            return;
        };
        let chat_id_for_task = chat_id.clone();
        let task = runtime.spawn(async move {
            match engine_slot.lock().await.clone() {
                Some(engine) => {
                    let send = engine
                        .send_rich_message(
                            chat_id_for_task.clone(),
                            vec![crate::domain::message_content::OutgoingBlock::Text {
                                text: message.body,
                                mentions: Vec::new(),
                                custom_emojis: Vec::new(),
                                format_markdown: true,
                            }],
                            client_message_id,
                            message.important,
                        )
                        .await;
                    match send {
                        Ok(_) => match engine.sync_chat(chat_id_for_task.clone()).await {
                            Ok(page) => {
                                let update = engine
                                    .cached_chat(chat_id_for_task)
                                    .await
                                    .ok()
                                    .flatten()
                                    .map(|conversation| {
                                        crate::startup_data::conversations_json(&[conversation])
                                    });
                                Ok((page, update))
                            }
                            Err(error) => Err(error),
                        },
                        Err(error) => Err(error),
                    }
                }
                None => Err(crate::errors::AppError::new(
                    "chat_engine_unavailable",
                    "A sessão de mensagens não está disponível.",
                )),
            }
        });
        cx.spawn(async move |root, cx| {
            let result = match task.await {
                Ok(result) => result,
                Err(_) => Err(crate::errors::AppError::new(
                    "chat_engine_unavailable",
                    "A sessão de mensagens não está disponível.",
                )),
            };
            let _ = root.update(cx, |root, cx| {
                if root.detached_chat_session != Some(session) {
                    return;
                }
                let Some(entry) = root.detached_chat_windows.get(&chat_id) else {
                    return;
                };
                match result {
                    Ok((page, update)) => {
                        let json = crate::infrastructure::remote::teams::messages_json(&page.items);
                        let messages = super::projection_chat::project_messages(&json);
                        let _ = entry.handle.update(cx, |view, _, cx| {
                            view.replace_messages(messages, cx);
                            view.set_conversation_issue(String::new(), cx);
                        });
                        if let Some(update) = update {
                            let dispatcher = root.backend.ui_dispatcher();
                            let _ = dispatcher.queue(move |mut backend| {
                                backend.as_mut().set_chat_sync_updates_json(update);
                            });
                        }
                    }
                    Err(_) => {
                        let issue = tr(
                            locale,
                            "chat-screen.detachedSendFailed",
                            "Não foi possível enviar a mensagem.",
                        );
                        let _ = entry.handle.update(cx, |view, _, cx| {
                            view.set_conversation_issue(issue.to_string(), cx);
                        });
                    }
                }
            });
        })
        .detach();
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
        self.pending_detached_chat_person = None;
        self.window_open_requests
            .retain(|key, _| !matches!(key, WindowOpenKey::DetachedChat(_)));
        for (_, entry) in self.detached_chat_windows.drain() {
            let DetachedChatWindow { handle, _on_close } = entry;
            drop(_on_close);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
}
