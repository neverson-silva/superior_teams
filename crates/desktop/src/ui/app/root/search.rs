use std::time::{Duration, Instant};

use super::*;
use crate::domain::{
    message::{ConversationMessageSearchFilters, ConversationMessageSearchPage},
    search::{CommanderSuggestions, GlobalSearchMessageResult},
};

const COMMANDER_SUGGESTIONS_CACHE_TTL: Duration = Duration::from_secs(5 * 60);

pub(super) struct CommanderSuggestionsCache {
    generation: u64,
    fetched_at: Instant,
    response: CommanderSuggestions,
}

impl CommanderSuggestionsCache {
    fn is_fresh_for(&self, generation: u64) -> bool {
        self.generation == generation && self.fetched_at.elapsed() < COMMANDER_SUGGESTIONS_CACHE_TTL
    }
}

#[derive(Default)]
pub(super) struct MessageSearchTasks {
    global: Option<gpui::Task<()>>,
    directory: Option<gpui::Task<()>>,
    attendee: Option<gpui::Task<()>>,
    suggestions: Option<gpui::Task<()>>,
    suggestions_prefetch: Option<gpui::Task<()>>,
    prefetch_generation: Option<u64>,
    conversation: Option<gpui::Task<()>>,
    context: Option<gpui::Task<()>>,
}

#[derive(Clone, Copy)]
pub(super) enum GlobalGraphSearchTarget {
    CurrentCategory,
    People,
    Files,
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

fn graph_search_file_is_image(mime_type: &str, file_name: &str) -> bool {
    let mime_type = mime_type.trim().to_ascii_lowercase();
    if mime_type.starts_with("image/") {
        return true;
    }
    let extension = file_name.rsplit_once('.').map(|(_, extension)| extension);
    matches!(
        extension.map(str::to_ascii_lowercase).as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "heic")
    )
}

fn graph_search_date_label(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Local).format("%d/%m/%Y").to_string())
        .unwrap_or_else(|_| value.to_owned())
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

fn commander_suggestion_time(value: &str) -> String {
    let Some(date) = chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.with_timezone(&Local))
    else {
        return String::new();
    };
    if date.date_naive() == Local::now().date_naive() {
        date.format("%H:%M").to_string()
    } else {
        date.format("%d/%m").to_string()
    }
}

fn valid_commander_url(value: &str) -> Option<String> {
    let url = url::Url::parse(value.trim()).ok()?;
    (url.scheme() == "https" && url.host_str().is_some()).then(|| url.to_string())
}

fn project_commander_suggestions(
    catalog: &ChatCatalog,
    profile_cache: &ChatProfileCache,
    server_suggestions: &CommanderSuggestions,
) -> (Vec<PersonSearchResult>, Vec<CommanderSuggestionResult>) {
    let people =
        catalog.project_server_person_suggestions(&server_suggestions.people, profile_cache, 6);
    let suggestions = server_suggestions
        .suggestions
        .iter()
        .take(6)
        .map(|suggestion| CommanderSuggestionResult {
            kind: suggestion.kind,
            id: suggestion.id.clone(),
            title: suggestion.title.clone(),
            subtitle: suggestion.subtitle.clone(),
            trailing: commander_suggestion_time(&suggestion.trailing),
            url: suggestion.url.clone(),
            chat_id: suggestion.chat_id.clone(),
            message_id: suggestion.message_id.clone(),
        })
        .collect();
    (people, suggestions)
}

impl AppRoot {
    pub(super) fn cancel_global_graph_search(&mut self) {
        self.message_search_tasks.directory = None;
    }

    pub(super) fn cancel_commander_suggestions(&mut self) {
        self.message_search_tasks.suggestions = None;
    }

    pub(super) fn reset_message_search(&mut self, cx: &mut Context<Self>) {
        self.message_search_tasks = MessageSearchTasks::default();
        self.commander_suggestions_cache = None;
        self.search.update(cx, |view, cx| {
            view.set_message_page(Vec::new(), 0, None, cx)
        });
        self.commander.update(cx, |view, cx| {
            view.set_message_results(Vec::new(), cx);
            view.clear_server_suggestions(cx);
        });
    }

    pub(super) fn prefetch_commander_suggestions(&mut self, cx: &mut Context<Self>) {
        if self.backend.rust().auth_state != AUTHENTICATED {
            return;
        }
        let expected_generation = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        if let Some(cache) = self.commander_suggestions_cache.as_ref() {
            if cache.generation == expected_generation && cache.is_fresh_for(expected_generation) {
                return;
            }
            if cache.generation != expected_generation {
                self.commander_suggestions_cache = None;
                self.commander
                    .update(cx, |view, cx| view.clear_server_suggestions(cx));
            }
        }
        if self.message_search_tasks.prefetch_generation == Some(expected_generation) {
            return;
        }

        // A different authenticated session may still have an old prefetch in
        // flight. Dropping its UI task cancels the associated backend query.
        self.message_search_tasks.suggestions_prefetch = None;
        self.message_search_tasks.prefetch_generation = Some(expected_generation);
        let task = cx.spawn(async move |root, cx| {
            let session_id = uuid::Uuid::new_v4().to_string();
            let job = root
                .update(cx, |root, _| {
                    root.backend.spawn_message_query(move |engine| async move {
                        engine
                            .commander_suggestions(String::new(), session_id)
                            .await
                    })
                })
                .ok()
                .flatten();
            let result = match job {
                Some(job) => SearchJob(job).finish().await,
                None => None,
            };
            let _ = root.update(cx, |root, cx| {
                if root.message_search_tasks.prefetch_generation == Some(expected_generation) {
                    root.message_search_tasks.suggestions_prefetch = None;
                    root.message_search_tasks.prefetch_generation = None;
                }
                if root
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    != expected_generation
                    || root.backend.rust().auth_state != AUTHENTICATED
                {
                    return;
                }
                let Some(Ok(server_suggestions)) = result else {
                    return;
                };
                root.commander_suggestions_cache = Some(CommanderSuggestionsCache {
                    generation: expected_generation,
                    fetched_at: Instant::now(),
                    response: server_suggestions.clone(),
                });
                if root
                    .commander
                    .read_with(cx, |view, _| view.open && view.query.trim().is_empty())
                {
                    root.apply_commander_suggestions(&server_suggestions, cx);
                }
            });
        });
        self.message_search_tasks.suggestions_prefetch = Some(task);
    }

    fn apply_commander_suggestions(
        &mut self,
        server_suggestions: &CommanderSuggestions,
        cx: &mut Context<Self>,
    ) {
        let (people, suggestions) = project_commander_suggestions(
            &self.chat_catalog,
            &self.chat_profile_cache,
            server_suggestions,
        );
        self.commander.update(cx, |view, cx| {
            view.set_server_suggestions(people, suggestions, cx);
        });
    }

    pub(super) fn request_commander_suggestions(
        &mut self,
        query: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.message_search_tasks.suggestions = None;
        if self.backend.rust().auth_state != AUTHENTICATED
            || query.chars().count() > 256
            || query.chars().any(char::is_control)
        {
            return;
        }
        let expected_generation = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        if query.trim().is_empty() {
            if let Some(cache) = self.commander_suggestions_cache.as_ref() {
                if cache.generation != expected_generation {
                    self.commander_suggestions_cache = None;
                    self.commander
                        .update(cx, |view, cx| view.clear_server_suggestions(cx));
                } else {
                    let cached_response = cache.response.clone();
                    let cache_is_fresh = cache.is_fresh_for(expected_generation);
                    if self.commander.read_with(cx, |view, _| {
                        view.matches_search_session(&query, &session_id)
                    }) {
                        self.apply_commander_suggestions(&cached_response, cx);
                    }
                    if cache_is_fresh {
                        return;
                    }
                }
            }
            if self.message_search_tasks.prefetch_generation == Some(expected_generation) {
                return;
            }
        }
        let delay = if query.trim().is_empty() {
            std::time::Duration::ZERO
        } else {
            std::time::Duration::from_millis(160)
        };
        self.message_search_tasks.suggestions = Some(cx.spawn(async move |root, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let query_for_job = query.clone();
            let session_for_job = session_id.clone();
            let job = root
                .update(cx, |root, _| {
                    root.backend.spawn_message_query(move |engine| async move {
                        engine
                            .commander_suggestions(query_for_job, session_for_job)
                            .await
                    })
                })
                .ok()
                .flatten();
            let Some(job) = job else {
                return;
            };
            let Some(result) = SearchJob(job).finish().await else {
                return;
            };
            let _ = root.update(cx, |root, cx| {
                if root
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    != expected_generation
                    || root.backend.rust().auth_state != AUTHENTICATED
                {
                    return;
                }
                let Ok(server_suggestions) = result else {
                    return;
                };
                if query.trim().is_empty() {
                    root.commander_suggestions_cache = Some(CommanderSuggestionsCache {
                        generation: expected_generation,
                        fetched_at: Instant::now(),
                        response: server_suggestions.clone(),
                    });
                }
                if root.commander.read_with(cx, |view, _| {
                    view.matches_search_session(&query, &session_id)
                }) {
                    root.apply_commander_suggestions(&server_suggestions, cx);
                }
            });
        }));
    }

    pub(super) fn open_commander_suggestion(
        &mut self,
        suggestion: CommanderSuggestionResult,
        cx: &mut Context<Self>,
    ) {
        self.cancel_commander_suggestions();
        use crate::domain::search::CommanderSuggestionKind as Kind;

        match suggestion.kind {
            Kind::Chat => {
                self.open_conversation_id(&suggestion.chat_id, cx);
            }
            Kind::Message => {
                self.open_message_result(
                    suggestion.chat_id,
                    suggestion.message_id,
                    Some(suggestion.title),
                    cx,
                );
            }
            Kind::File | Kind::Event => {
                if let Some(url) = valid_commander_url(&suggestion.url) {
                    cx.open_url(&url);
                } else {
                    self.open_commander_query(
                        suggestion.title,
                        if suggestion.kind == Kind::File {
                            SearchCategory::Files
                        } else {
                            SearchCategory::Meetings
                        },
                        cx,
                    );
                }
            }
            Kind::Channel => {
                self.search_results_visible = false;
                self.page = NavigationTarget::Teams;
                self.rail
                    .update(cx, |view, cx| view.set_page(NavigationTarget::Teams, cx));
                self.teams.update(cx, |view, cx| {
                    if !suggestion.subtitle.is_empty() {
                        view.set_selected_team(Some(&suggestion.subtitle));
                    }
                    view.set_selected_channel(Some(&suggestion.title));
                    cx.notify();
                });
            }
            Kind::Team => {
                self.search_results_visible = false;
                self.page = NavigationTarget::Teams;
                self.rail
                    .update(cx, |view, cx| view.set_page(NavigationTarget::Teams, cx));
                self.teams.update(cx, |view, cx| {
                    view.set_selected_team(Some(&suggestion.title));
                    cx.notify();
                });
            }
            Kind::Text => {
                let query = if suggestion.id.trim().is_empty() {
                    suggestion.title
                } else {
                    suggestion.id
                };
                self.open_commander_query(query, SearchCategory::All, cx);
            }
        }
    }

    fn open_commander_query(
        &mut self,
        query: String,
        category: SearchCategory,
        cx: &mut Context<Self>,
    ) {
        if query.trim().is_empty() {
            return;
        }
        self.search.update(cx, |view, cx| {
            view.query = query;
            view.category = category;
            cx.notify();
        });
        self.search_results_visible = true;
        self.rail
            .update(cx, |view, cx| view.set_selection_visible(false, cx));
        self.request_global_message_search(0, cx);
        self.request_global_graph_search(GlobalGraphSearchTarget::CurrentCategory, 0, cx);
    }

    pub(super) fn request_schedule_people_search(
        &mut self,
        query: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        self.message_search_tasks.attendee = None;
        if query.chars().count() < 2
            || query.chars().any(char::is_control)
            || query.contains('@')
            || !self.schedule_dialog.read_with(cx, |view, _| {
                view.attendee_search_is_current(&query, generation)
            })
        {
            return;
        }
        if self.backend.rust().auth_state != AUTHENTICATED {
            self.set_schedule_people_search_issue(
                &query,
                generation,
                "Entre na conta para pesquisar pessoas.",
                cx,
            );
            return;
        }

        let expected_generation = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let expected_query = query.clone();
        self.message_search_tasks.attendee = Some(cx.spawn(async move |root, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(160))
                .await;
            let job = root
                .update(cx, |root, cx| {
                    let is_current = root
                        .backend
                        .rust()
                        .startup_generation
                        .load(Ordering::Acquire)
                        == expected_generation
                        && root.backend.rust().auth_state == AUTHENTICATED
                        && root.schedule_dialog.read_with(cx, |view, _| {
                            view.attendee_search_is_current(&expected_query, generation)
                        });
                    if !is_current {
                        return None;
                    }
                    let search_query = expected_query.clone();
                    root.backend.spawn_message_query(move |engine| async move {
                        engine.search_people(search_query, 0).await
                    })
                })
                .ok()
                .flatten();
            let Some(job) = job else {
                let _ = root.update(cx, |root, cx| {
                    let issue = tr(
                        root.locale,
                        "search.schedule.peopleStartFailed",
                        "Não foi possível iniciar a pesquisa de pessoas.",
                    )
                    .to_string();
                    root.set_schedule_people_search_issue(&expected_query, generation, &issue, cx);
                });
                return;
            };
            let Some(result) = SearchJob(job).finish().await else {
                let _ = root.update(cx, |root, cx| {
                    let issue = tr(
                        root.locale,
                        "search.schedule.peopleSearchInterrupted",
                        "A pesquisa de pessoas foi interrompida.",
                    )
                    .to_string();
                    root.set_schedule_people_search_issue(&expected_query, generation, &issue, cx);
                });
                return;
            };
            let _ = root.update(cx, |root, cx| {
                if root
                    .backend
                    .rust()
                    .startup_generation
                    .load(Ordering::Acquire)
                    != expected_generation
                    || root.backend.rust().auth_state != AUTHENTICATED
                    || !root.schedule_dialog.read_with(cx, |view, _| {
                        view.attendee_search_is_current(&expected_query, generation)
                    })
                {
                    return;
                }
                let (suggestions, issue) = match result {
                    Ok(page) => {
                        let suggestions: Vec<ScheduleAttendeeSuggestion> = page
                            .items
                            .into_iter()
                            .filter_map(|person| {
                                let email = if person.email.trim().is_empty() {
                                    person.user_principal_name
                                } else {
                                    person.email
                                };
                                if !email.contains('@') || email.chars().any(char::is_whitespace) {
                                    return None;
                                }
                                let detail =
                                    [person.job_title, person.department, person.company_name]
                                        .into_iter()
                                        .filter(|part| !part.trim().is_empty())
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                Some(ScheduleAttendeeSuggestion {
                                    display_name: person.display_name,
                                    email,
                                    detail,
                                })
                            })
                            .take(12)
                            .collect();
                        let issue = suggestions.is_empty().then(|| {
                            tr(
                                root.locale,
                                "search.schedule.noPeopleFound",
                                "Nenhuma pessoa encontrada.",
                            )
                            .to_string()
                        });
                        (suggestions, issue)
                    }
                    Err(error) => {
                        let (key, fallback) =
                            if matches!(error.code.as_str(), "graph_forbidden" | "auth_required") {
                                (
                                    "search.global.peoplePermission",
                                    "A conta não tem permissão para pesquisar pessoas.",
                                )
                            } else {
                                (
                                    "search.global.peopleIssue",
                                    "Não foi possível pesquisar pessoas agora.",
                                )
                            };
                        (Vec::new(), Some(tr(root.locale, key, fallback).to_string()))
                    }
                };
                root.schedule_dialog.update(cx, |view, cx| {
                    view.set_attendee_search_results(
                        &expected_query,
                        generation,
                        suggestions,
                        issue,
                    );
                    cx.notify();
                });
            });
        }));
    }

    fn set_schedule_people_search_issue(
        &mut self,
        query: &str,
        generation: u64,
        issue: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.schedule_dialog.read_with(cx, |view, _| {
            view.attendee_search_is_current(query, generation)
        }) {
            return;
        }
        self.schedule_dialog.update(cx, |view, cx| {
            view.set_attendee_search_results(query, generation, Vec::new(), Some(issue.to_owned()));
            cx.notify();
        });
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
            self.commander.read(cx).category
        };
        if offset == 0 {
            self.search.update(cx, |view, cx| {
                view.set_message_page(Vec::new(), 0, None, cx)
            });
            self.commander.update(cx, |view, cx| {
                view.set_message_results(Vec::new(), cx);
                let query_valid = (1..=256).contains(&query.chars().count())
                    && !query.chars().any(char::is_control);
                view.set_searching(
                    !full_page
                        && query_valid
                        && matches!(category, SearchCategory::All | SearchCategory::Messages),
                    cx,
                );
            });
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
            self.commander.update(cx, |view, cx| {
                view.set_search_issue(
                    tr(
                        view.locale,
                        "search.flyout.remoteIssue",
                        "Não foi possível pesquisar agora.",
                    )
                    .to_string(),
                    cx,
                );
            });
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
                    Err(error) => {
                        let issue = root.search.read_with(cx, |view, _| {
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
                            tr(view.locale, key, fallback).to_string()
                        });
                        root.search.update(cx, |view, cx| {
                            view.set_message_search_issue(issue.clone().into(), cx);
                        });
                        root.commander.update(cx, |view, cx| {
                            view.set_search_issue(issue, cx);
                        });
                    }
                }
            });
        }));
    }

    pub(super) fn request_global_graph_search(
        &mut self,
        target: GlobalGraphSearchTarget,
        offset: usize,
        cx: &mut Context<Self>,
    ) {
        self.message_search_tasks.directory = None;
        let (query, category, locale) = self.search.read_with(cx, |view, _| {
            (view.query.trim().to_owned(), view.category, view.locale)
        });
        let (search_people, search_files, people_offset, files_offset) = match target {
            GlobalGraphSearchTarget::People => (true, false, offset, 0),
            GlobalGraphSearchTarget::Files => (false, true, 0, offset),
            GlobalGraphSearchTarget::CurrentCategory => match category {
                SearchCategory::All => (true, true, 0, 0),
                SearchCategory::People => (true, false, 0, 0),
                SearchCategory::Files | SearchCategory::Images => (false, true, 0, 0),
                _ => (false, false, 0, 0),
            },
        };
        if offset == 0 {
            self.search.update(cx, |view, cx| {
                view.reset_graph_search(search_people, search_files, cx);
            });
        }
        if !self.search_results_visible || query.is_empty() || (!search_people && !search_files) {
            return;
        }
        if !(1..=256).contains(&query.chars().count()) || query.chars().any(char::is_control) {
            return;
        }
        if self.backend.rust().auth_state != AUTHENTICATED {
            self.search.update(cx, |view, cx| {
                if search_people {
                    view.set_people_search_issue(
                        tr(
                            locale,
                            "search.global.signInRequired",
                            "Entre para pesquisar pessoas.",
                        ),
                        cx,
                    );
                }
                if search_files {
                    view.set_files_search_issue(
                        tr(
                            locale,
                            "search.global.signInRequired",
                            "Entre para pesquisar arquivos.",
                        ),
                        cx,
                    );
                }
            });
            return;
        }

        let expected = self
            .backend
            .rust()
            .startup_generation
            .load(Ordering::Acquire);
        let expected_query = query.clone();
        let expected_category = category;
        self.message_search_tasks.directory = Some(cx.spawn(async move |root, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(160))
                .await;
            let job = root
                .update(cx, |root, cx| {
                    let is_current = root.search_results_visible
                        && root.search.read_with(cx, |view, _| {
                            view.query.trim() == expected_query
                                && view.category == expected_category
                        });
                    if !is_current {
                        return None;
                    }
                    root.backend.spawn_message_query(move |engine| async move {
                        let (people, files) = tokio::join!(
                            async {
                                if search_people {
                                    Some(engine.search_people(query.clone(), people_offset).await)
                                } else {
                                    None
                                }
                            },
                            async {
                                if search_files {
                                    Some(engine.search_files(query.clone(), files_offset).await)
                                } else {
                                    None
                                }
                            }
                        );
                        Ok((people, files))
                    })
                })
                .ok()
                .flatten();
            let Some(job) = job else {
                let _ = root.update(cx, |root, cx| {
                    if !root.search_results_visible
                        || root.search.read_with(cx, |view, _| {
                            view.query.trim() != expected_query
                                || view.category != expected_category
                        })
                    {
                        return;
                    }
                    root.search.update(cx, |view, cx| {
                        if search_people {
                            view.set_people_search_issue(
                                tr(
                                    locale,
                                    "search.global.peopleIssue",
                                    "Não foi possível pesquisar pessoas agora.",
                                ),
                                cx,
                            );
                        }
                        if search_files {
                            view.set_files_search_issue(
                                tr(
                                    locale,
                                    "search.global.filesIssue",
                                    "Não foi possível pesquisar arquivos agora.",
                                ),
                                cx,
                            );
                        }
                    });
                });
                return;
            };
            let job = SearchJob(job);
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
                    || root.search.read_with(cx, |view, _| {
                        view.query.trim() != expected_query || view.category != expected_category
                    })
                {
                    return;
                }
                let Ok((people_result, files_result)) = result else {
                    return;
                };
                if let Some(result) = people_result {
                    match result {
                        Ok(page) => {
                            let candidates = page
                                .items
                                .into_iter()
                                .map(|person| {
                                    let user_id = if person.id.is_empty() {
                                        person.user_principal_name.clone()
                                    } else {
                                        person.id.clone()
                                    };
                                    let address = if person.email.is_empty() {
                                        person.user_principal_name
                                    } else {
                                        person.email
                                    };
                                    let subtitle =
                                        [person.job_title, person.department, person.company_name]
                                            .into_iter()
                                            .filter(|part| !part.trim().is_empty())
                                            .collect::<Vec<_>>()
                                            .join(" · ");
                                    crate::domain::search::CommanderPersonSuggestion {
                                        reference_id: String::new(),
                                        user_id,
                                        address,
                                        display_name: person.display_name,
                                        subtitle,
                                    }
                                })
                                .collect::<Vec<_>>();
                            let people = root.chat_catalog.project_server_person_suggestions(
                                &candidates,
                                &root.chat_profile_cache,
                                25,
                            );
                            root.search.update(cx, |view, cx| {
                                view.set_people_search_page(
                                    people,
                                    people_offset,
                                    page.next_offset,
                                    cx,
                                );
                            });
                        }
                        Err(error) => {
                            let issue = if matches!(
                                error.code.as_str(),
                                "graph_forbidden" | "auth_required"
                            ) {
                                tr(
                                    locale,
                                    "search.global.peoplePermission",
                                    "A conta não tem permissão para pesquisar pessoas.",
                                )
                            } else {
                                tr(
                                    locale,
                                    "search.global.peopleIssue",
                                    "Não foi possível pesquisar pessoas agora.",
                                )
                            };
                            root.search
                                .update(cx, |view, cx| view.set_people_search_issue(issue, cx));
                        }
                    }
                }
                if let Some(result) = files_result {
                    match result {
                        Ok(page) => {
                            let files = page
                                .items
                                .into_iter()
                                .map(|file| {
                                    let category = if graph_search_file_is_image(
                                        &file.mime_type,
                                        &file.file_name,
                                    ) {
                                        "Imagem"
                                    } else {
                                        "Arquivo"
                                    };
                                    crate::ui::search::FileSearchResult {
                                        file_name: file.file_name,
                                        sender: file.owner,
                                        date: graph_search_date_label(&file.modified_at),
                                        web_url: file.web_url,
                                        mime_type: file.mime_type,
                                        category: category.to_owned(),
                                    }
                                })
                                .collect();
                            root.search.update(cx, |view, cx| {
                                view.set_files_search_page(
                                    files,
                                    files_offset,
                                    page.next_offset,
                                    cx,
                                );
                            });
                        }
                        Err(error) => {
                            let issue = if matches!(
                                error.code.as_str(),
                                "graph_forbidden" | "auth_required"
                            ) {
                                tr(
                                    locale,
                                    "search.global.filesPermission",
                                    "A conta não tem permissão para pesquisar arquivos.",
                                )
                            } else {
                                tr(
                                    locale,
                                    "search.global.filesIssue",
                                    "Não foi possível pesquisar arquivos agora.",
                                )
                            };
                            root.search
                                .update(cx, |view, cx| view.set_files_search_issue(issue, cx));
                        }
                    }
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
        self.commander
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
                    && root
                        .chat
                        .read(cx)
                        .accepts_conversation_search(&chat_id, revision)
                {
                    if let Ok(outcome) = &result
                        && let Some(conversation) = outcome.refreshed_chat.as_ref()
                    {
                        let updates = crate::startup_data::conversations_json(
                            std::slice::from_ref(conversation),
                        );
                        let ui_dispatcher = root.backend.ui_dispatcher();
                        let _ = ui_dispatcher.queue(move |mut backend| {
                            backend.as_mut().set_chat_sync_updates_json(updates);
                        });
                    }
                    let result: Result<ConversationMessageSearchPage, ()> =
                        result.map(|outcome| outcome.page).map_err(|_| ());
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
        self.clear_chat_notifications(&chat_id, cx);
        self.page = NavigationTarget::Chat;
        self.search_results_visible = false;
        self.rail
            .update(cx, |view, cx| view.set_page(NavigationTarget::Chat, cx));
        self.commander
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
