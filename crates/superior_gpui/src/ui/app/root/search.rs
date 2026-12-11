use super::*;
use crate::domain::{
    message::{ConversationMessageSearchFilters, ConversationMessageSearchPage},
    search::GlobalSearchMessageResult,
};

#[derive(Default)]
pub(super) struct MessageSearchTasks {
    global: Option<gpui::Task<()>>,
    conversation: Option<gpui::Task<()>>,
    context: Option<gpui::Task<()>>,
}

// When an input changes, dropping the UI task stops the associated Tokio job.
// The view and account checks also cover database work already executing.
struct SearchJob<T>(tokio::task::JoinHandle<T>);

impl<T> SearchJob<T> {
    async fn finish(mut self) -> Option<T> {
        (&mut self.0).await.ok()
    }
}

impl<T> Drop for SearchJob<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn date_filter(value: &str, end: bool) -> Result<Option<String>, ()> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    let date = NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").map_err(|_| ())?;
    let date = if end {
        date.succ_opt().ok_or(())?
    } else {
        date
    };
    let local = Local
        .from_local_datetime(&date.and_time(NaiveTime::MIN))
        .earliest()
        .ok_or(())?;
    Ok(Some(local.with_timezone(&Utc).to_rfc3339()))
}

fn with_date_filters(
    mut filters: ConversationMessageSearchFilters,
) -> Result<ConversationMessageSearchFilters, ()> {
    filters.after = date_filter(filters.after.as_deref().unwrap_or_default(), false)?;
    filters.before = date_filter(filters.before.as_deref().unwrap_or_default(), true)?;
    Ok(filters)
}

fn project_global_message(hit: GlobalSearchMessageResult) -> MessageSearchResult {
    let date = chrono::DateTime::parse_from_rfc3339(&hit.created_at)
        .ok()
        .map(|date| date.with_timezone(&Local));
    MessageSearchResult {
        chat_id: hit.chat_id,
        message_id: hit.message_id,
        chat_title: hit.chat_title,
        author: hit.sender_name,
        body: hit.summary,
        time: date
            .as_ref()
            .map_or_else(String::new, |date| date.format("%H:%M").to_string()),
        date: date.map_or_else(String::new, |date| date.format("%Y-%m-%d").to_string()),
        has_attachment: hit.has_files || hit.has_images,
    }
}

impl AppRoot {
    pub(super) fn reset_message_search(&mut self, cx: &mut Context<Self>) {
        self.message_search_tasks = MessageSearchTasks::default();
        self.search.update(cx, |view, cx| {
            view.set_message_page(Vec::new(), 0, None, cx)
        });
        self.search_flyout
            .update(cx, |view, cx| view.set_message_results(Vec::new(), cx));
    }

    pub(super) fn request_global_message_search(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.message_search_tasks.global = None;
        let (query, category, sender, after, before) = self.search.read_with(cx, |view, _| {
            (
                view.query.trim().to_owned(),
                view.category,
                view.sender_filter.clone(),
                view.after_filter.clone(),
                view.before_filter.clone(),
            )
        });
        let full_page = self.search_results_visible;
        let category = if full_page {
            category
        } else {
            self.search_flyout.read(cx).category
        };
        if offset == 0 {
            self.search.update(cx, |view, cx| {
                view.set_message_page(Vec::new(), 0, None, cx)
            });
            self.search_flyout
                .update(cx, |view, cx| view.set_message_results(Vec::new(), cx));
        }
        if !(1..=256).contains(&query.chars().count())
            || query.chars().any(char::is_control)
            || !matches!(category, SearchCategory::All | SearchCategory::Messages)
        {
            return;
        }
        if self.backend.rust().auth_state != AUTHENTICATED {
            if offset == 0 {
                let lowered = query.to_lowercase();
                let hits = self.chat.read_with(cx, |view, _| {
                    let chat_id = view.selected_chat_id();
                    view.active_message_window(chat_id)
                        .iter()
                        .rev()
                        .filter(|message| {
                            message.body.to_lowercase().contains(&lowered)
                                || message.author.to_lowercase().contains(&lowered)
                        })
                        .take(25)
                        .map(|message| MessageSearchResult {
                            chat_id: chat_id.to_owned(),
                            message_id: message.id.clone(),
                            chat_title: view.selected_chat_title().to_owned(),
                            author: message.author.clone(),
                            body: message.body.chars().take(500).collect(),
                            time: message.time.clone(),
                            date: message.date.clone(),
                            has_attachment: message.has_attachment,
                        })
                        .collect()
                });
                self.publish_global_message_search(hits, 0, None, cx);
            }
            return;
        }
        let Ok(filters) = with_date_filters(ConversationMessageSearchFilters {
            sender: full_page.then_some(sender),
            after: full_page.then_some(after),
            before: full_page.then_some(before),
            ..Default::default()
        }) else {
            self.search.update(cx, |view, cx| {
                view.set_message_search_issue(
                    tr(
                        view.locale,
                        "errors.search_filter_invalid",
                        "Filtro de pesquisa inválido.",
                    ),
                    cx,
                );
            });
            return;
        };
        let expected = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let Some(job) = self.backend.spawn_message_query(move |engine| async move {
            engine.search_global_messages(query, offset, filters).await
        }) else {
            return;
        };
        let job = SearchJob(job);
        self.message_search_tasks.global = Some(cx.spawn(async move |root, cx| {
            let Some(result) = job.finish().await else {
                return;
            };
            let _ = root.update(cx, |root, cx| {
                if root
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    != expected
                    || root.backend.rust().auth_state != AUTHENTICATED
                {
                    return;
                }
                match result {
                    Ok((hits, next)) => root.publish_global_message_search(
                        hits.into_iter().map(project_global_message).collect(),
                        offset,
                        next,
                        cx,
                    ),
                    Err(error) => root.search.update(cx, |view, cx| {
                        let (key, fallback) = if error.code == "remote_message_search_failed" {
                            (
                                "errors.microsoft_request_failed",
                                "A solicitação à Microsoft não foi concluída.",
                            )
                        } else {
                            (
                                "search.global.localIssue",
                                "Parte do histórico local não pôde ser pesquisada.",
                            )
                        };
                        view.set_message_search_issue(tr(view.locale, key, fallback), cx);
                    }),
                }
            });
        }));
    }

    fn publish_global_message_search(
        &mut self,
        hits: Vec<MessageSearchResult>,
        offset: usize,
        next: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let suggestions = hits.iter().take(5).cloned().collect();
        self.search
            .update(cx, |view, cx| view.set_message_page(hits, offset, next, cx));
        self.search_flyout
            .update(cx, |view, cx| view.set_message_results(suggestions, cx));
    }

    pub(super) fn cancel_conversation_message_search(&mut self) {
        self.message_search_tasks.conversation = None;
    }

    pub(super) fn request_conversation_message_search(
        &mut self,
        chat_id: String,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.cancel_conversation_message_search();
        if self.backend.rust().auth_state != AUTHENTICATED
            || !self
                .chat
                .read(cx)
                .accepts_conversation_search(&chat_id, revision)
        {
            return;
        }
        let Ok(filters) = with_date_filters(filters) else {
            self.chat.update(cx, |view, cx| {
                view.set_conversation_search_page(&chat_id, revision, Err(()), cx);
            });
            return;
        };
        let expected = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let query_chat = chat_id.clone();
        let Some(job) = self.backend.spawn_message_query(move |engine| async move {
            engine
                .search_conversation_messages(query_chat, query, offset, filters)
                .await
        }) else {
            self.chat.update(cx, |view, cx| {
                view.set_conversation_search_page(&chat_id, revision, Err(()), cx);
            });
            return;
        };
        let job = SearchJob(job);
        self.message_search_tasks.conversation = Some(cx.spawn(async move |root, cx| {
            let Some(result) = job.finish().await else {
                return;
            };
            let _ = root.update(cx, |root, cx| {
                if root
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    == expected
                    && root.backend.rust().auth_state == AUTHENTICATED
                {
                    let result: Result<ConversationMessageSearchPage, ()> = result.map_err(|_| ());
                    root.chat.update(cx, |view, cx| {
                        view.set_conversation_search_page(&chat_id, revision, result, cx);
                    });
                }
            });
        }));
    }

    pub(super) fn open_message_result(
        &mut self,
        chat_id: String,
        message_id: String,
        chat_title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.message_search_tasks.context = None;
        self.cancel_conversation_message_search();
        if chat_id.is_empty() || message_id.is_empty() {
            return;
        }
        let authenticated = self.backend.rust().auth_state == AUTHENTICATED;
        let opened = self.chat.update(cx, |view, cx| {
            view.set_selected_chat(Some(chat_id.clone()));
            if view.selected_chat_id() != chat_id {
                return false;
            }
            view.set_search_chat_title(chat_title);
            if authenticated {
                view.mark_opened_chat_read(&chat_id);
            }
            cx.notify();
            true
        });
        if !opened {
            return;
        }
        self.page = NavigationTarget::Chat;
        self.search_results_visible = false;
        self.rail
            .update(cx, |view, cx| view.set_page(NavigationTarget::Chat, cx));
        self.search_flyout
            .update(cx, |view, cx| view.set_open(false, cx));
        if !authenticated || chat_id.starts_with("local:") {
            self.chat
                .update(cx, |view, cx| view.jump_to_visible_message(&message_id, cx));
            return;
        }
        if self.backend.rust().selected_chat_id != chat_id {
            Pin::new(&mut self.backend).select_chat(chat_id.clone());
        }
        if self
            .chat
            .read(cx)
            .active_message_window(&chat_id)
            .iter()
            .any(|message| message.id == message_id)
        {
            self.chat
                .update(cx, |view, cx| view.jump_to_visible_message(&message_id, cx));
            return;
        }
        let expected = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let selection = self
            .backend
            .rust()
            .selection_generation
            .load(Ordering::Acquire);
        let request_chat = chat_id.clone();
        let Some(job) = self.backend.spawn_message_query(move |engine| async move {
            engine.load_message_context(request_chat, message_id).await
        }) else {
            return;
        };
        let job = SearchJob(job);
        self.message_search_tasks.context = Some(cx.spawn(async move |root, cx| {
            let Some(result) = job.finish().await else {
                return;
            };
            let _ = root.update(cx, |root, cx| {
                let backend = root.backend.rust();
                if backend.startup_generation.load(Ordering::Acquire) != expected
                    || backend.selection_generation.load(Ordering::Acquire) != selection
                    || backend.selected_chat_id != chat_id
                    || root.chat.read(cx).selected_chat_id() != chat_id
                {
                    return;
                }
                let locale = root.locale;
                if result.is_ok() {
                    Pin::new(&mut root.backend).invalidate_message_pages();
                }
                root.chat.update(cx, |view, cx| match result {
                    Ok(context) => view.show_message_context(
                        &context.chat_id,
                        context.target_message_id,
                        project_messages(&crate::startup_data::messages_json(&context.items)),
                        context.has_more_older,
                        context.has_more_newer,
                        cx,
                    ),
                    Err(_) => view.set_notice(
                        tr(
                            locale,
                            "search.conversation.openError",
                            "Não foi possível abrir esta mensagem.",
                        )
                        .to_string(),
                        cx,
                    ),
                });
            });
        }));
    }
}
