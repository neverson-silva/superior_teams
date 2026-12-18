use std::{rc::Rc, time::Duration};

use gpui::{
    Animation, AnimationExt, Bounds, Context, Entity, FocusHandle, Pixels, Render, ScrollHandle,
    Size, Styled, Window, div, img, point, prelude::*, px, rgb, size,
};

use crate::ui::{
    assets::fluent_icon,
    chat::{
        ChatAvatarData, PresenceBadgeVariant, avatar_image_source, avatar_presence_badge,
        render_conversation_avatar_sized,
    },
    i18n::{Locale, localize_backend_text, tr},
    teams::TeamTextField,
    theme::Theme,
};

use super::CommanderSuggestionResult;
use super::{ConversationSearchResult, MessageSearchResult, PersonSearchResult, SearchCategory};

const MAX_COMMANDER_PEOPLE: usize = 6;
const MAX_COMMANDER_SUGGESTIONS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommanderIntent {
    CategoryChanged(SearchCategory),
    SearchChanged(String),
    SuggestionsChanged {
        query: String,
        session_id: String,
    },
    SelectPersonSearch(String),
    OpenPersonSuggestion {
        user_id: String,
        display_name: String,
        conversation_title: String,
    },
    OpenSuggestion(CommanderSuggestionResult),
    OpenMessage {
        chat_id: String,
        message_id: String,
        chat_title: String,
    },
    ShowAll(SearchCategory),
    PositiveFeedback,
    NegativeFeedback,
    Dismissed,
}

pub struct GlobalCommanderView {
    pub theme: Theme,
    pub locale: Locale,
    pub open: bool,
    visible: bool,
    closing: bool,
    focus_pending: bool,
    restore_focus_pending: bool,
    pub query: String,
    pub category: SearchCategory,
    animation_generation: u64,
    pub people: Vec<PersonSearchResult>,
    pub recent_conversations: Vec<ConversationSearchResult>,
    pub suggestions: Vec<CommanderSuggestionResult>,
    pub message_results: Vec<MessageSearchResult>,
    pub is_searching: bool,
    pub search_issue: Option<String>,
    pub last_intent: Option<CommanderIntent>,
    intent_handler: Option<Rc<dyn Fn(CommanderIntent)>>,
    search_field: Entity<TeamTextField>,
    search_focus: FocusHandle,
    trigger_focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    category_focus_handles: Vec<FocusHandle>,
    people_focus_handles: Vec<FocusHandle>,
    suggestion_focus_handles: Vec<FocusHandle>,
    message_focus_handles: Vec<FocusHandle>,
    clear_focus: Option<FocusHandle>,
    feedback_focus_handles: Vec<FocusHandle>,
    show_all_focus: Option<FocusHandle>,
    recent_conversation_avatars: Vec<ChatAvatarData>,
    suggestions_scroll: ScrollHandle,
    message_scroll: ScrollHandle,
    selected_result: Option<CommanderTarget>,
    search_session_id: String,
    server_suggestions_requested: bool,
    server_suggestions_loaded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommanderTarget {
    Person(usize),
    Suggestion(usize),
    Message(usize),
}

impl GlobalCommanderView {
    pub fn new(
        cx: &mut Context<Self>,
        theme: Theme,
        locale: Locale,
        trigger_focus: FocusHandle,
    ) -> Self {
        let weak_self = cx.entity().downgrade();
        let search_field = cx.new(|field_cx| {
            let weak = weak_self.clone();
            TeamTextField::new(
                field_cx,
                theme,
                locale,
                "search.flyout.placeholder",
                "Pesquisar",
                "",
                None,
                36.,
                theme.color("surface0"),
                theme.color_rgb("divider"),
                true,
                move |query, app| {
                    if let Some(view) = weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.query = query.clone();
                            this.is_searching = !query.trim().is_empty();
                            this.search_issue = None;
                            this.selected_result = None;
                            this.message_results.clear();
                            this.begin_server_suggestions_query(&query);
                            this.emit(CommanderIntent::SearchChanged(query));
                            this.emit(CommanderIntent::SuggestionsChanged {
                                query: this.query.clone(),
                                session_id: this.search_session_id.clone(),
                            });
                            cx.notify();
                        });
                    }
                },
            )
            .with_id("global-commander-search-field")
            .with_font_size(16.)
            .with_line_height(20.)
            .without_chrome()
            .with_horizontal_insets(0., 0.)
            .with_tab_stop(true)
        });
        let search_focus = search_field.read(cx).focus_handle();
        Self {
            theme,
            locale,
            open: false,
            visible: false,
            closing: false,
            focus_pending: false,
            restore_focus_pending: false,
            query: String::new(),
            category: SearchCategory::All,
            animation_generation: 0,
            people: Vec::new(),
            recent_conversations: Vec::new(),
            suggestions: Vec::new(),
            message_results: Vec::new(),
            is_searching: false,
            search_issue: None,
            last_intent: None,
            intent_handler: None,
            search_field,
            search_focus,
            trigger_focus,
            previous_focus: None,
            category_focus_handles: Vec::new(),
            people_focus_handles: Vec::new(),
            suggestion_focus_handles: Vec::new(),
            message_focus_handles: Vec::new(),
            clear_focus: None,
            feedback_focus_handles: Vec::new(),
            show_all_focus: None,
            recent_conversation_avatars: Vec::new(),
            suggestions_scroll: ScrollHandle::new(),
            message_scroll: ScrollHandle::new(),
            selected_result: None,
            search_session_id: uuid::Uuid::new_v4().to_string(),
            server_suggestions_requested: false,
            server_suggestions_loaded: false,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(CommanderIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(CommanderIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query.clone();
        self.is_searching = false;
        self.search_issue = None;
        self.selected_result = None;
        self.begin_server_suggestions_query(&query);
        self.search_field
            .update(cx, |field, cx| field.set_text(query, cx));
        self.emit(CommanderIntent::SuggestionsChanged {
            query: self.query.clone(),
            session_id: self.search_session_id.clone(),
        });
        cx.notify();
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open == open {
            return;
        }
        self.open = open;
        self.visible = true;
        self.closing = !open;
        self.animation_generation = self.animation_generation.wrapping_add(1);
        if open {
            self.search_session_id = uuid::Uuid::new_v4().to_string();
            self.begin_server_suggestions_query(&self.query.clone());
            self.focus_pending = true;
            self.restore_focus_pending = false;
            self.emit(CommanderIntent::SuggestionsChanged {
                query: self.query.clone(),
                session_id: self.search_session_id.clone(),
            });
        } else {
            self.restore_focus_pending = true;
            let generation = self.animation_generation;
            let delay = if cx.reduce_motion() {
                Duration::ZERO
            } else {
                Duration::from_millis(180)
            };
            let commander = cx.entity().downgrade();
            cx.spawn(async move |_, cx: &mut gpui::AsyncApp| {
                cx.background_executor().timer(delay).await;
                let _ = commander.update(cx, |view, cx| {
                    if !view.open && view.animation_generation == generation {
                        view.visible = false;
                        view.closing = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn open_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_open(true, cx);
        if !self.search_focus.is_focused(window) {
            self.previous_focus = window.focused(cx);
            window.focus(&self.search_focus, cx);
        }
        self.focus_pending = false;
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        if self.theme == theme && self.locale == locale {
            return;
        }
        self.theme = theme;
        self.locale = locale;
        self.search_field
            .update(cx, |field, cx| field.set_theme_locale(theme, locale, cx));
        cx.notify();
    }

    pub fn set_suggestions(
        &mut self,
        people: Vec<PersonSearchResult>,
        conversations: Vec<ConversationSearchResult>,
        avatars: Vec<ChatAvatarData>,
        cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.search.global_commander.set_suggestions");
        if !self.server_suggestions_requested && !self.server_suggestions_loaded {
            self.people = people.into_iter().take(MAX_COMMANDER_PEOPLE).collect();
            self.suggestions = conversations
                .iter()
                .take(MAX_COMMANDER_SUGGESTIONS)
                .map(|row| CommanderSuggestionResult {
                    kind: crate::domain::search::CommanderSuggestionKind::Chat,
                    id: row.chat_id.clone(),
                    title: row.title.clone(),
                    subtitle: row.preview.clone(),
                    trailing: row.date.clone(),
                    chat_id: row.chat_id.clone(),
                    ..Default::default()
                })
                .collect();
        }
        self.recent_conversations = conversations;
        self.recent_conversation_avatars = avatars;
        cx.notify();
    }

    pub(crate) fn set_server_suggestions(
        &mut self,
        people: Vec<PersonSearchResult>,
        suggestions: Vec<CommanderSuggestionResult>,
        cx: &mut Context<Self>,
    ) {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.search.global_commander.set_server_suggestions",
        );
        self.server_suggestions_loaded = true;
        self.people = people.into_iter().take(MAX_COMMANDER_PEOPLE).collect();
        self.suggestions = suggestions
            .into_iter()
            .take(MAX_COMMANDER_SUGGESTIONS)
            .collect();
        cx.notify();
    }

    fn begin_server_suggestions_query(&mut self, query: &str) {
        // Keep the last empty-query suggestions visible while the five-minute
        // cache is being reused or refreshed. Non-empty searches replace them.
        if !query.trim().is_empty() {
            self.people.clear();
            self.suggestions.clear();
            self.server_suggestions_loaded = false;
        }
        self.server_suggestions_requested = true;
    }

    pub(crate) fn matches_search_session(&self, query: &str, session_id: &str) -> bool {
        self.open && self.search_session_id == session_id && self.query.trim() == query.trim()
    }

    pub(crate) fn clear_server_suggestions(&mut self, cx: &mut Context<Self>) {
        self.server_suggestions_loaded = false;
        self.server_suggestions_requested = false;
        self.people.clear();
        self.suggestions.clear();
        self.recent_conversations.clear();
        self.recent_conversation_avatars.clear();
        cx.notify();
    }

    pub(crate) fn set_message_results(
        &mut self,
        messages: Vec<MessageSearchResult>,
        cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.search.global_commander.set_message_results");
        self.message_results = messages;
        self.is_searching = false;
        self.search_issue = None;
        cx.notify();
    }

    pub(crate) fn set_searching(&mut self, searching: bool, cx: &mut Context<Self>) {
        self.is_searching = searching;
        if searching {
            self.search_issue = None;
        }
        cx.notify();
    }

    pub(crate) fn set_search_issue(&mut self, issue: String, cx: &mut Context<Self>) {
        self.search_issue = Some(issue);
        self.is_searching = false;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<CommanderIntent> {
        self.last_intent.take()
    }

    fn emit(&mut self, intent: CommanderIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn choose_category(
        &mut self,
        category: SearchCategory,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.category = category;
        self.selected_result = None;
        self.emit(CommanderIntent::CategoryChanged(category));
        cx.notify();
    }

    fn choose_person(
        &mut self,
        person: &PersonSearchResult,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_open(false, cx);
        self.emit(CommanderIntent::OpenPersonSuggestion {
            user_id: person.user_id.clone(),
            display_name: person.display_name.clone(),
            conversation_title: person.conversation_title.clone(),
        });
        cx.notify();
    }

    fn choose_suggestion(
        &mut self,
        suggestion: CommanderSuggestionResult,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_open(false, cx);
        self.emit(CommanderIntent::OpenSuggestion(suggestion));
        cx.notify();
    }

    fn choose_message(
        &mut self,
        chat_id: String,
        message_id: String,
        chat_title: String,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_open(false, cx);
        self.emit(CommanderIntent::OpenMessage {
            chat_id,
            message_id,
            chat_title,
        });
        cx.notify();
    }

    fn show_all(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.set_open(false, cx);
        self.emit(CommanderIntent::ShowAll(self.category));
        cx.notify();
    }

    fn clear_query(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.is_searching = false;
        self.search_issue = None;
        self.selected_result = None;
        self.message_results.clear();
        self.begin_server_suggestions_query("");
        self.search_field
            .update(cx, |field, cx| field.set_text(String::new(), cx));
        window.focus(&self.search_focus, cx);
        self.emit(CommanderIntent::SearchChanged(String::new()));
        self.emit(CommanderIntent::SuggestionsChanged {
            query: String::new(),
            session_id: self.search_session_id.clone(),
        });
        cx.notify();
    }

    fn navigation_targets(&self) -> Vec<CommanderTarget> {
        if self.query.trim().is_empty() {
            self.people
                .iter()
                .enumerate()
                .map(|(index, _)| CommanderTarget::Person(index))
                .chain(
                    self.suggestions
                        .iter()
                        .enumerate()
                        .map(|(index, _)| CommanderTarget::Suggestion(index)),
                )
                .collect()
        } else {
            self.matching_messages()
                .iter()
                .enumerate()
                .map(|(index, _)| CommanderTarget::Message(index))
                .collect()
        }
    }

    fn target_focus(&self, target: CommanderTarget) -> Option<&FocusHandle> {
        match target {
            CommanderTarget::Person(index) => self.people_focus_handles.get(index),
            CommanderTarget::Suggestion(index) => self.suggestion_focus_handles.get(index),
            CommanderTarget::Message(index) => self.message_focus_handles.get(index),
        }
    }

    fn focus_target(
        &mut self,
        target: CommanderTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(focus) = self.target_focus(target).cloned() {
            window.focus(&focus, cx);
        }
        match target {
            CommanderTarget::Person(_) => self.suggestions_scroll.scroll_to_item(1),
            CommanderTarget::Suggestion(index) => {
                self.suggestions_scroll
                    .scroll_to_item(if self.people.is_empty() {
                        index + 1
                    } else {
                        index + 4
                    });
            }
            // The scroll view's first direct child is the section heading.
            CommanderTarget::Message(index) => self.message_scroll.scroll_to_item(index + 1),
        }
        self.selected_result = Some(target);
        cx.notify();
    }

    fn open_target(&mut self, target: CommanderTarget, cx: &mut Context<Self>) {
        match target {
            CommanderTarget::Person(index) => {
                if let Some(person) = self.people.get(index).cloned() {
                    self.set_open(false, cx);
                    self.emit(CommanderIntent::OpenPersonSuggestion {
                        user_id: person.user_id.clone(),
                        display_name: person.display_name.clone(),
                        conversation_title: person.conversation_title.clone(),
                    });
                }
            }
            CommanderTarget::Suggestion(index) => {
                if let Some(suggestion) = self.suggestions.get(index).cloned() {
                    self.set_open(false, cx);
                    self.emit(CommanderIntent::OpenSuggestion(suggestion));
                }
            }
            CommanderTarget::Message(index) => {
                if let Some(message) = self.matching_messages().get(index) {
                    let (chat_id, message_id, chat_title) = (
                        message.chat_id.clone(),
                        message.message_id.clone(),
                        message.chat_title.clone(),
                    );
                    self.set_open(false, cx);
                    self.emit(CommanderIntent::OpenMessage {
                        chat_id,
                        message_id,
                        chat_title,
                    });
                }
            }
        }
        cx.notify();
    }

    fn handle_commander_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.set_open(false, cx);
            self.emit(CommanderIntent::Dismissed);
            cx.stop_propagation();
            cx.notify();
        } else if matches!(
            event.keystroke.key.as_str(),
            "down" | "arrowdown" | "up" | "arrowup"
        ) {
            let targets = self.navigation_targets();
            if !targets.is_empty() {
                let focused = targets.iter().position(|target| {
                    self.target_focus(*target)
                        .is_some_and(|focus| focus.is_focused(window))
                });
                let current = self
                    .selected_result
                    .and_then(|selected| targets.iter().position(|target| *target == selected))
                    .or(focused);
                let next = if matches!(event.keystroke.key.as_str(), "down" | "arrowdown") {
                    current.map_or(0, |index| (index + 1) % targets.len())
                } else {
                    current.map_or(targets.len() - 1, |index| {
                        if index == 0 {
                            targets.len() - 1
                        } else {
                            index - 1
                        }
                    })
                };
                self.focus_target(targets[next], window, cx);
                cx.stop_propagation();
            }
        } else if matches!(event.keystroke.key.as_str(), "enter" | "return") {
            if let Some(target) = self.navigation_targets().into_iter().find(|target| {
                self.target_focus(*target)
                    .is_some_and(|focus| focus.is_focused(window))
            }) {
                self.open_target(target, cx);
            } else if let Some(index) = self
                .category_focus_handles
                .iter()
                .position(|focus| focus.is_focused(window))
            {
                if let Some(category) = commander_categories().get(index).copied() {
                    self.category = category;
                    self.emit(CommanderIntent::CategoryChanged(category));
                }
            } else if !self.query.trim().is_empty() {
                self.set_open(false, cx);
                self.emit(CommanderIntent::ShowAll(self.category));
            }
            cx.stop_propagation();
            cx.notify();
        } else if event.keystroke.key == "tab" {
            let mut focus_order = vec![self.search_focus.clone()];
            if !self.query.trim().is_empty()
                && let Some(clear_focus) = &self.clear_focus
            {
                focus_order.push(clear_focus.clone());
            }
            focus_order.extend(self.category_focus_handles.iter().cloned());
            if self.query.trim().is_empty() {
                focus_order.extend(
                    self.people_focus_handles
                        .iter()
                        .take(self.people.len())
                        .cloned(),
                );
                focus_order.extend(
                    self.suggestion_focus_handles
                        .iter()
                        .take(self.suggestions.len())
                        .cloned(),
                );
            } else {
                focus_order.extend(
                    self.message_focus_handles
                        .iter()
                        .take(self.message_results.len())
                        .cloned(),
                );
                if let Some(show_all_focus) = &self.show_all_focus {
                    focus_order.push(show_all_focus.clone());
                }
            }
            focus_order.extend(self.feedback_focus_handles.iter().cloned());
            if !focus_order.is_empty() {
                let current = focus_order
                    .iter()
                    .position(|focus| focus.is_focused(window))
                    .unwrap_or(0);
                let next = if event.keystroke.modifiers.shift {
                    current.checked_sub(1).unwrap_or(focus_order.len() - 1)
                } else {
                    (current + 1) % focus_order.len()
                };
                window.focus(&focus_order[next], cx);
                self.selected_result = None;
                cx.stop_propagation();
            }
        }
    }

    fn dismiss_on_backdrop(
        &mut self,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open {
            self.set_open(false, cx);
            self.emit(CommanderIntent::Dismissed);
        }
    }

    fn matching_messages(&self) -> Vec<MessageSearchResult> {
        if self.query.trim().is_empty()
            || !matches!(
                self.category,
                SearchCategory::All | SearchCategory::Messages
            )
        {
            Vec::new()
        } else {
            self.message_results.clone()
        }
    }

    fn category_chip(
        &self,
        category: SearchCategory,
        index: usize,
        focus: FocusHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let selected = self.category == category;
        let focused = focus.is_focused(window);
        let label = category_label(category, self.locale);
        div()
            .id(index)
            .h(px(28.))
            .px(px(10.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .track_focus(&focus)
            .focusable()
            .text_size(px(13.))
            .font_weight(if selected {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::MEDIUM
            })
            .text_color(rgb(theme.color_rgb(if selected {
                "appText"
            } else {
                "muted"
            })))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event, window, cx| {
                this.choose_category(category, event, window, cx)
            }))
            .when(selected, |chip| chip.bg(theme.color("commanderSelected")))
            .when(focused, |chip| {
                chip.border_1()
                    .border_color(rgb(theme.color_rgb("commanderFocus")))
            })
            .hover(|style| style.bg(theme.color("commanderHover")))
            .child(fluent_icon(
                category_icon(category),
                if selected { "brand" } else { "muted" },
                14.,
            ))
            .child(label)
    }
}

impl Render for GlobalCommanderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.global_commander");
        if !self.visible {
            return div().size(px(0.)).into_any_element();
        }

        let theme = self.theme;
        let query_empty = self.query.trim().is_empty();
        let locale = self.locale;
        let matching_messages = self.matching_messages();
        if self.focus_pending {
            if !self.search_focus.is_focused(window) {
                self.previous_focus = window.focused(cx);
                window.focus(&self.search_focus, cx);
            }
            self.focus_pending = false;
        }
        if self.restore_focus_pending {
            if let Some(previous_focus) = self.previous_focus.take() {
                window.focus(&previous_focus, cx);
            } else {
                window.focus(&self.trigger_focus, cx);
            }
            self.restore_focus_pending = false;
        }

        let categories = commander_categories();
        while self.category_focus_handles.len() < categories.len() {
            self.category_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        while self.people_focus_handles.len() < self.people.len() {
            self.people_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        while self.suggestion_focus_handles.len() < self.suggestions.len() {
            self.suggestion_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        while self.message_focus_handles.len() < matching_messages.len() {
            self.message_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        while self.feedback_focus_handles.len() < 2 {
            self.feedback_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        let show_all_focus = self
            .show_all_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        if !query_empty && self.clear_focus.is_none() {
            self.clear_focus = Some(cx.focus_handle().tab_stop(true));
        }

        let viewport = window.viewport_size();
        let width = (viewport.width / px(1.) - 32.).clamp(0., 760.);
        let filter_rows = category_rows(width);
        let footer_rows = if width < 480. { 2. } else { 1. };
        let filter_height =
            16. + filter_rows as f32 * 28. + (filter_rows.saturating_sub(1) as f32 * 4.);
        let footer_height = if footer_rows > 1. { 58. } else { 42. };
        let body_height = preferred_body_height(
            query_empty,
            self.people.len(),
            self.suggestions.len(),
            matching_messages.len(),
            self.is_searching,
            self.search_issue.is_some(),
            width,
        );
        let bounds = global_commander_bounds(
            viewport,
            62. + filter_height + body_height + footer_height + 2.,
        );
        let palette_width = bounds.size.width / px(1.);
        let mut category_chips = Vec::with_capacity(categories.len());
        for (index, category) in categories.iter().copied().enumerate() {
            category_chips.push(
                self.category_chip(
                    category,
                    index,
                    self.category_focus_handles[index].clone(),
                    window,
                    cx,
                )
                .into_any_element(),
            );
        }

        let search_focused = self.search_focus.is_focused(window);
        let input = div()
            .id("global-commander-input")
            .w_full()
            .h(px(60.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(18.))
            .child(fluent_icon("SearchRegular", "muted", 20.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(self.search_field.clone()),
            )
            .when(!query_empty, |input| {
                let focus = self
                    .clear_focus
                    .as_ref()
                    .expect("clear focus is initialized");
                input.child(
                    div()
                        .id("global-commander-clear")
                        .role(gpui::Role::Button)
                        .aria_label(tr(locale, "search.flyout.clear", "Limpar pesquisa"))
                        .accessibility_id("global-commander-clear")
                        .size(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .track_focus(focus)
                        .focusable()
                        .cursor_pointer()
                        .text_color(rgb(theme.color_rgb("muted")))
                        .on_click(cx.listener(Self::clear_query))
                        .hover(|style| style.bg(theme.color("commanderHover")))
                        .child(fluent_icon("Dismiss16Regular", "muted", 14.)),
                )
            })
            .child(
                div()
                    .flex_none()
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(theme.color_rgb("commanderBorder")))
                    .text_size(px(10.))
                    .line_height(px(12.))
                    .text_color(rgb(theme.color_rgb("muted")))
                    .child(tr(locale, "search.flyout.close", "Esc")),
            );

        let input_rule = div()
            .w_full()
            .h(px(if search_focused { 2. } else { 1. }))
            .flex_none()
            .bg(rgb(if search_focused {
                theme.color_rgb("commanderFocus")
            } else {
                theme.color_rgb("commanderBorder")
            }));

        let people_section_visible = query_empty && !self.people.is_empty();
        let suggestions_visible = query_empty && !self.suggestions.is_empty();
        let mut suggestions = div()
            .id("search-suggestions")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.suggestions_scroll)
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(16.))
            .py(px(12.));

        if people_section_visible {
            suggestions = suggestions.child(section_heading(
                tr(locale, "search.flyout.people", "Pessoas"),
                theme,
            ));
            let mut people_grid = div().w_full().flex().flex_wrap().items_start().gap(px(4.));
            for (index, person) in self.people.iter().enumerate() {
                let focus = self.people_focus_handles[index].clone();
                let focused = focus.is_focused(window)
                    || self.selected_result == Some(CommanderTarget::Person(index));
                let photo = person
                    .profile_photo
                    .as_deref()
                    .and_then(avatar_image_source);
                let mut avatar = div()
                    .relative()
                    .size(px(40.))
                    .flex_none()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgb(if person.tint == 0 {
                        theme.color_rgb("surface3")
                    } else {
                        person.tint
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                    .child(if person.initials.is_empty() {
                        initials(&person.display_name)
                    } else {
                        person.initials.clone()
                    });
                if let Some(photo) = photo {
                    avatar = avatar.child(
                        img(photo)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded_full()
                            .object_fit(gpui::ObjectFit::Cover)
                            .with_fallback(|| div().into_any_element()),
                    );
                }
                if !person.presence.trim().is_empty() && person.presence != "unknown" {
                    avatar = avatar.child(
                        avatar_presence_badge(
                            theme,
                            &person.presence,
                            PresenceBadgeVariant::ChatMessage,
                            theme.color_rgb("globalSearchBackground"),
                        )
                        .absolute()
                        .right_0()
                        .bottom_0(),
                    );
                }
                people_grid = people_grid.child(
                    div()
                        .id(("commander-person", index))
                        .role(gpui::Role::Button)
                        .aria_label(person.display_name.clone())
                        .w(px(((palette_width - 68.) / 6.).max(80.)))
                        .min_w(px(80.))
                        .h(px(92.))
                        .p(px(6.))
                        .flex()
                        .flex_none()
                        .flex_col()
                        .items_center()
                        .justify_start()
                        .gap(px(7.))
                        .rounded(px(6.))
                        .track_focus(&focus)
                        .focusable()
                        .cursor_pointer()
                        .when(focused, |item| {
                            item.bg(theme.color("commanderSelected"))
                                .border_1()
                                .border_color(rgb(theme.color_rgb("commanderFocus")))
                        })
                        .hover(|style| style.bg(theme.color("commanderHover")))
                        .on_click(cx.listener(move |this, event, window, cx| {
                            let person = this.people[index].clone();
                            this.choose_person(&person, event, window, cx)
                        }))
                        .child(avatar)
                        .child(
                            div()
                                .w_full()
                                .line_clamp(2)
                                .text_ellipsis()
                                .text_center()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(theme.color_rgb("appText")))
                                .child(person.display_name.clone()),
                        ),
                );
            }
            suggestions = suggestions.child(people_grid);
        }

        if people_section_visible && suggestions_visible {
            suggestions = suggestions.child(
                div()
                    .id("commander-section-divider")
                    .w_full()
                    .h(px(1.))
                    .my(px(4.))
                    .bg(theme.color("commanderBorder")),
            );
        }
        if suggestions_visible {
            suggestions = suggestions.child(section_heading(
                tr(locale, "search.flyout.suggestions", "Sugestões"),
                theme,
            ));
            for (index, row) in self.suggestions.iter().enumerate() {
                let title = localize_backend_text(locale, &row.title);
                let preview = localize_backend_text(locale, &row.subtitle);
                let suggestion = row.clone();
                let focus = self.suggestion_focus_handles[index].clone();
                let focused = focus.is_focused(window)
                    || self.selected_result == Some(CommanderTarget::Suggestion(index));
                let local_avatar = self
                    .recent_conversation_avatars
                    .iter()
                    .enumerate()
                    .find(|(recent_index, _)| {
                        self.recent_conversations
                            .get(*recent_index)
                            .is_some_and(|conversation| {
                                !row.chat_id.is_empty() && conversation.chat_id == row.chat_id
                            })
                    })
                    .and_then(|(recent_index, avatar)| {
                        self.recent_conversations
                            .get(recent_index)
                            .map(|conversation| (conversation, avatar))
                    });
                let icon_name = match row.kind {
                    crate::domain::search::CommanderSuggestionKind::Chat => "ChatRegular",
                    crate::domain::search::CommanderSuggestionKind::File => "DocumentRegular",
                    crate::domain::search::CommanderSuggestionKind::Message => "ChatRegular",
                    crate::domain::search::CommanderSuggestionKind::Channel => "PeopleTeamRegular",
                    crate::domain::search::CommanderSuggestionKind::Team => "PeopleTeamRegular",
                    crate::domain::search::CommanderSuggestionKind::Event => "CalendarMonthRegular",
                    crate::domain::search::CommanderSuggestionKind::Text => "SearchRegular",
                };
                let leading_icon = suggestion_icon_badge(theme, icon_name);
                let trailing_visual = match row.kind {
                    crate::domain::search::CommanderSuggestionKind::Chat
                    | crate::domain::search::CommanderSuggestionKind::Message => local_avatar
                        .map(|(conversation, data)| conversation_avatar(theme, conversation, data))
                        .unwrap_or_else(|| suggestion_chat_avatar(theme, &row.title)),
                    crate::domain::search::CommanderSuggestionKind::File => {
                        suggestion_icon_badge(theme, file_suggestion_icon(&row.title))
                    }
                    crate::domain::search::CommanderSuggestionKind::Channel
                    | crate::domain::search::CommanderSuggestionKind::Team => {
                        suggestion_icon_badge(theme, "PeopleTeamRegular")
                    }
                    crate::domain::search::CommanderSuggestionKind::Event => {
                        suggestion_icon_badge(theme, "CalendarMonthRegular")
                    }
                    crate::domain::search::CommanderSuggestionKind::Text => {
                        suggestion_icon_badge(theme, "SearchRegular")
                    }
                };
                suggestions = suggestions.child(
                    div()
                        .id(("commander-suggestion", index))
                        .role(gpui::Role::Button)
                        .w_full()
                        .h(px(52.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .track_focus(&focus)
                        .focusable()
                        .cursor_pointer()
                        .when(focused, |item| {
                            item.bg(theme.color("commanderSelected"))
                                .border_1()
                                .border_color(rgb(theme.color_rgb("commanderFocus")))
                        })
                        .hover(|style| style.bg(theme.color("commanderHover")))
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.choose_suggestion(suggestion.clone(), event, window, cx)
                        }))
                        .child(leading_icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(14.))
                                        .line_height(px(18.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(theme.color_rgb("appText")))
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(rgb(theme.color_rgb("muted")))
                                        .truncate()
                                        .child(preview),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(rgb(theme.color_rgb("muted")))
                                .child(row.trailing.clone()),
                        )
                        .child(trailing_visual)
                        .child(fluent_icon("ArrowRightRegular", "muted", 14.)),
                );
            }
        }
        if !people_section_visible && !suggestions_visible {
            suggestions = suggestions.child(empty_commander_hint(theme, locale));
        }

        let mut results = div()
            .id("search-flyout-message-list")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.message_scroll)
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(16.))
            .py(px(10.));
        if !query_empty {
            if matching_messages.is_empty() {
                let status: gpui::SharedString = if let Some(issue) = &self.search_issue {
                    issue.clone().into()
                } else if self.is_searching {
                    tr(locale, "search.flyout.searching", "Pesquisando…")
                } else {
                    tr(
                        locale,
                        "search.flyout.noResults",
                        "Nenhum resultado encontrado no conteúdo disponível.",
                    )
                };
                results = results.child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h(px(88.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .text_size(px(13.))
                        .text_color(rgb(theme.color_rgb("muted")))
                        .child(if self.is_searching {
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(theme.color("commanderFocus"))
                                .into_any_element()
                        } else {
                            fluent_icon("SearchRegular", "muted", 16.).into_any_element()
                        })
                        .child(status),
                );
            } else {
                results = results.child(section_heading(
                    category_label(self.category, locale),
                    theme,
                ));
                for (index, row) in matching_messages.iter().enumerate() {
                    let chat_id = row.chat_id.clone();
                    let message_id = row.message_id.clone();
                    let chat_title = row.chat_title.clone();
                    let focus = self.message_focus_handles[index].clone();
                    let focused = focus.is_focused(window)
                        || self.selected_result == Some(CommanderTarget::Message(index));
                    let avatar = self
                        .recent_conversations
                        .iter()
                        .position(|conversation| {
                            conversation.chat_id == row.chat_id
                                || (!conversation.title.is_empty()
                                    && conversation.title == row.chat_title)
                        })
                        .and_then(|recent_index| {
                            self.recent_conversations
                                .get(recent_index)
                                .zip(self.recent_conversation_avatars.get(recent_index))
                        })
                        .map(|(conversation, data)| conversation_avatar(theme, conversation, data))
                        .unwrap_or_else(|| {
                            let icon = if row.has_attachment {
                                "DocumentRegular"
                            } else {
                                "ChatRegular"
                            };
                            div()
                                .size(px(32.))
                                .flex_none()
                                .rounded_full()
                                .bg(theme.color("surface3"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(fluent_icon(icon, "muted", 16.))
                                .into_any_element()
                        });
                    let date = if row.date.is_empty() {
                        row.time.clone()
                    } else if row.time.is_empty() {
                        row.date.clone()
                    } else {
                        format!("{} · {}", row.date, row.time)
                    };
                    results = results.child(
                        div()
                            .id(("flyout-message", index))
                            .role(gpui::Role::Button)
                            .w_full()
                            .h(px(58.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .track_focus(&focus)
                            .focusable()
                            .cursor_pointer()
                            .when(focused, |item| {
                                item.bg(theme.color("commanderSelected"))
                                    .border_1()
                                    .border_color(rgb(theme.color_rgb("commanderFocus")))
                            })
                            .hover(|style| style.bg(theme.color("commanderHover")))
                            .on_click(cx.listener(move |this, event, window, cx| {
                                this.choose_message(
                                    chat_id.clone(),
                                    message_id.clone(),
                                    chat_title.clone(),
                                    event,
                                    window,
                                    cx,
                                )
                            }))
                            .child(avatar)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(14.))
                                            .line_height(px(18.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(theme.color_rgb("appText")))
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                localize_backend_text(locale, &row.author),
                                                localize_backend_text(locale, &row.chat_title)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(12.))
                                            .line_height(px(16.))
                                            .text_color(rgb(theme.color_rgb("muted")))
                                            .truncate()
                                            .child(localize_backend_text(locale, &row.body)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.color_rgb("muted")))
                                    .child(date),
                            ),
                    );
                }
            }
            results = results.child(
                div()
                    .id("search-show-all")
                    .role(gpui::Role::Button)
                    .aria_label(tr(
                        locale,
                        "search.flyout.showAll",
                        "Exibir todos os resultados",
                    ))
                    .w_full()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .mt(px(4.))
                    .rounded(px(6.))
                    .track_focus(&show_all_focus)
                    .focusable()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme.color_rgb("brandBright")))
                    .on_click(cx.listener(Self::show_all))
                    .hover(|style| style.bg(theme.color("commanderHover")))
                    .child(tr(
                        locale,
                        "search.flyout.showAll",
                        "Exibir todos os resultados",
                    ))
                    .child(fluent_icon("ArrowRightRegular", "brand", 14.)),
            );
        }

        let body = if query_empty { suggestions } else { results };
        let animation_generation = self.animation_generation;
        let closing = self.closing;
        let reduce_motion = cx.reduce_motion();
        let animation_duration = if reduce_motion {
            Duration::ZERO
        } else {
            Duration::from_millis(160)
        };
        let panel = div()
            .id("global-commander")
            .role(gpui::Role::Dialog)
            .aria_label(tr(locale, "search.flyout.aria", "Pesquisa global"))
            .accessibility_id("global-commander")
            .occlude()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
            .bg(crate::ui::shared::modal_surface_color(theme))
            .shadow(crate::ui::shared::modal_shadow(theme))
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(Self::handle_commander_key))
            .child(input)
            .child(input_rule)
            .child(
                div()
                    .id("global-commander-filters")
                    .w_full()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .px(px(16.))
                    .py(px(8.))
                    .children(category_chips),
            )
            .child(body)
            .child(
                div()
                    .id("global-commander-footer")
                    .w_full()
                    .min_h(px(footer_height))
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(7.))
                    .border_t_1()
                    .border_color(rgb(theme.color_rgb("commanderBorder")))
                    .bg(theme.color("commanderFooter"))
                    .rounded_bl(px(11.))
                    .rounded_br(px(11.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(14.))
                            .child(keyboard_hint(
                                "↑ ↓",
                                tr(locale, "search.flyout.navigate", "Navegar"),
                                theme,
                            ))
                            .child(keyboard_hint(
                                "↵",
                                tr(locale, "search.flyout.open", "Abrir"),
                                theme,
                            ))
                            .child(keyboard_hint(
                                "Esc",
                                tr(locale, "search.flyout.closeAction", "Fechar"),
                                theme,
                            )),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.color_rgb("muted")))
                            .child(tr(locale, "search.flyout.feedback", "Enviar comentários"))
                            .child(feedback_button(
                                "ThumbLikeRegular",
                                tr(locale, "search.flyout.positiveUnavailable", "Útil"),
                                self.feedback_focus_handles[0].clone(),
                                CommanderIntent::PositiveFeedback,
                                theme,
                                window,
                                cx,
                            ))
                            .child(feedback_button(
                                "ThumbDislikeRegular",
                                tr(locale, "search.flyout.negativeUnavailable", "Não útil"),
                                self.feedback_focus_handles[1].clone(),
                                CommanderIntent::NegativeFeedback,
                                theme,
                                window,
                                cx,
                            )),
                    ),
            )
            .with_animation(
                ("global-commander-panel", animation_generation),
                Animation::new(animation_duration)
                    .with_easing(|progress| 1.0 - (1.0 - progress).powi(3)),
                move |element, progress| {
                    let visibility = if closing { 1.0 - progress } else { progress };
                    element.top(bounds.origin.y + px(6.0 * (1.0 - visibility)))
                },
            );

        div()
            .id("global-commander-scrim")
            .absolute()
            .inset_0()
            .bg(crate::ui::shared::modal_backdrop_color(theme))
            .on_click(cx.listener(Self::dismiss_on_backdrop))
            .child(panel)
            .with_animation(
                ("global-commander-scrim", animation_generation),
                Animation::new(animation_duration)
                    .with_easing(|progress| 1.0 - (1.0 - progress).powi(3)),
                move |element, progress| {
                    element.opacity(if closing { 1.0 - progress } else { progress })
                },
            )
            .into_any_element()
    }
}
fn commander_categories() -> [SearchCategory; 7] {
    [
        SearchCategory::All,
        SearchCategory::Messages,
        SearchCategory::Files,
        SearchCategory::Channels,
        SearchCategory::Groups,
        SearchCategory::Meetings,
        SearchCategory::Images,
    ]
}

fn category_icon(category: SearchCategory) -> &'static str {
    match category {
        SearchCategory::All => "SearchRegular",
        SearchCategory::Messages => "ChatRegular",
        SearchCategory::Files => "DocumentRegular",
        SearchCategory::People => "PeopleRegular",
        SearchCategory::Channels => "NumberSymbolRegular",
        SearchCategory::Groups => "PeopleTeamRegular",
        SearchCategory::Meetings => "CalendarMonthRegular",
        SearchCategory::Images => "ImageAddRegular",
    }
}

fn category_rows(width: f32) -> usize {
    if width < 380. {
        3
    } else if width < 720. {
        2
    } else {
        1
    }
}

fn preferred_body_height(
    query_empty: bool,
    people: usize,
    conversations: usize,
    messages: usize,
    searching: bool,
    has_issue: bool,
    width: f32,
) -> f32 {
    if query_empty {
        let inner_width = (width - 32.).max(0.);
        let person_width = ((width - 68.) / 6.).max(80.);
        let columns = ((inner_width + 4.) / (person_width + 4.))
            .floor()
            .clamp(1., 6.) as usize;
        let people_rows = people.div_ceil(columns);
        let people_height = (people > 0)
            .then(|| 20. + people_rows as f32 * 92. + people_rows.saturating_sub(1) as f32 * 4.)
            .unwrap_or(0.);
        let conversation_height = (conversations > 0)
            .then(|| 20. + conversations as f32 * 52.)
            .unwrap_or(0.);
        if people == 0 && conversations == 0 {
            116.
        } else {
            let has_divider = people > 0 && conversations > 0;
            let child_count = usize::from(people > 0) * 2
                + usize::from(conversations > 0) * (conversations + 1)
                + usize::from(has_divider);
            let inter_child_gaps = child_count.saturating_sub(1) as f32 * 8.;
            let divider_height = if has_divider { 9. } else { 0. };
            (24. + people_height + conversation_height + divider_height + inter_child_gaps)
                .min(440.)
        }
    } else if searching || has_issue || messages == 0 {
        136.
    } else {
        (86. + messages as f32 * 60.).min(440.)
    }
}

fn global_commander_bounds(window_size: Size<Pixels>, preferred_height: f32) -> Bounds<Pixels> {
    let window_width = window_size.width / px(1.);
    let window_height = window_size.height / px(1.);
    let width = (window_width - 32.0).min(760.0).max(0.0);
    let top = 72.0_f32.min((window_height - 200.0).max(12.));
    let height = preferred_height.min((window_height - top - 20.0).max(0.0));

    Bounds::new(
        point(px(((window_width - width) / 2.0).max(8.0)), px(top)),
        size(px(width), px(height)),
    )
}

fn section_heading(label: gpui::SharedString, theme: Theme) -> gpui::Div {
    div()
        .w_full()
        .h(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme.color_rgb("muted")))
        .child(label)
}

fn empty_commander_hint(theme: Theme, locale: Locale) -> impl IntoElement {
    div()
        .w_full()
        .flex_1()
        .min_h(px(92.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .text_size(px(13.))
        .text_color(rgb(theme.color_rgb("muted")))
        .child(fluent_icon("SearchRegular", "muted", 20.))
        .child(tr(
            locale,
            "search.flyout.placeholder",
            "Pesquisar pessoas, mensagens, arquivos...",
        ))
}

fn conversation_avatar(
    theme: Theme,
    row: &ConversationSearchResult,
    avatar: &ChatAvatarData,
) -> gpui::AnyElement {
    let generated_initials = initials(&row.title);
    render_conversation_avatar_sized(
        theme,
        if row.initials.is_empty() {
            &generated_initials
        } else {
            &row.initials
        },
        if row.tint == 0 {
            theme.avatar_palette_color(0)
        } else {
            row.tint
        },
        row.group,
        row.meeting,
        &avatar.members,
        avatar.profile_photo.as_deref(),
        false,
        avatar.custom_avatar.as_deref(),
        &row.chat_id,
        theme.color("globalSearchBackground"),
        32.,
    )
}

fn suggestion_chat_avatar(theme: Theme, title: &str) -> gpui::AnyElement {
    let title_initials = initials(title);
    let mut avatar = div()
        .size(px(32.))
        .flex_none()
        .rounded_full()
        .bg(theme.color("surface3"))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme.color_rgb("appText")));
    avatar = if title_initials.is_empty() {
        avatar.child(fluent_icon("ChatRegular", "muted", 16.))
    } else {
        avatar.child(title_initials)
    };
    avatar.into_any_element()
}

fn suggestion_icon_badge(theme: Theme, icon: &'static str) -> gpui::AnyElement {
    div()
        .size(px(32.))
        .flex_none()
        .rounded_full()
        .bg(theme.color("surface3"))
        .flex()
        .items_center()
        .justify_center()
        .child(fluent_icon(icon, "muted", 16.))
        .into_any_element()
}

fn file_suggestion_icon(title: &str) -> &'static str {
    let extension = std::path::Path::new(title)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" => "ImageRegular",
        "mp4" | "mov" | "mkv" | "webm" | "avi" => "VideoRegular",
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" => "Speaker2Regular",
        "pdf" | "doc" | "docx" | "txt" | "rtf" | "xls" | "xlsx" | "csv" | "ppt" | "pptx" => {
            "DocumentTextRegular"
        }
        _ => "DocumentRegular",
    }
}

fn keyboard_hint(keys: &str, label: gpui::SharedString, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .text_color(rgb(theme.color_rgb("muted")))
        .child(
            div()
                .min_w(px(22.))
                .h(px(22.))
                .px(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(theme.color_rgb("commanderBorder")))
                .bg(theme.color("commanderFooter"))
                .text_size(px(10.))
                .text_color(rgb(theme.color_rgb("appText")))
                .child(keys.to_owned()),
        )
        .child(label)
}

fn feedback_button(
    icon: &'static str,
    label: gpui::SharedString,
    focus: FocusHandle,
    intent: CommanderIntent,
    theme: Theme,
    window: &Window,
    cx: &mut Context<GlobalCommanderView>,
) -> impl IntoElement {
    let focused = focus.is_focused(window);
    div()
        .id(icon)
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .track_focus(&focus)
        .focusable()
        .when(focused, |button| {
            button
                .border_1()
                .border_color(rgb(theme.color_rgb("commanderFocus")))
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.emit(intent.clone());
            cx.notify();
        }))
        .hover(|style| style.bg(theme.color("commanderHover")))
        .child(fluent_icon(icon, "muted", 14.))
}

fn category_label(category: SearchCategory, locale: Locale) -> gpui::SharedString {
    let (key, fallback) = match category {
        SearchCategory::All => ("search.flyout.all", "Tudo"),
        SearchCategory::People => ("search.categories.people", "Pessoas"),
        SearchCategory::Messages => ("search.categories.messages", "Mensagens"),
        SearchCategory::Files => ("search.categories.files", "Arquivos"),
        SearchCategory::Channels => ("search.categories.channels", "Canais"),
        SearchCategory::Groups => ("search.categories.groups", "Chats em grupo"),
        SearchCategory::Meetings => ("search.categories.meetings", "Reuniões"),
        SearchCategory::Images => ("search.categories.images", "Imagens"),
    };
    tr(locale, key, fallback)
}

#[cfg(test)]
mod layout_tests {
    use super::{category_rows, global_commander_bounds, preferred_body_height};
    use gpui::{px, size};

    #[test]
    fn category_layout_adapts_to_available_width() {
        assert_eq!(category_rows(760.), 1);
        assert_eq!(category_rows(700.), 2);
        assert_eq!(category_rows(500.), 2);
        assert_eq!(category_rows(340.), 3);
    }

    #[test]
    fn initial_body_grows_for_real_content_without_a_large_empty_section() {
        let empty = preferred_body_height(true, 0, 0, 0, false, false, 760.);
        let populated = preferred_body_height(true, 6, 3, 0, false, false, 760.);
        let one_result = preferred_body_height(false, 0, 0, 1, false, false, 760.);

        assert_eq!(empty, 116.);
        assert_eq!(populated, 369.);
        assert_eq!(one_result, 146.);
        assert!(populated > empty);
        assert!(populated <= 440.);
    }

    #[test]
    fn commander_bounds_stay_inside_a_short_viewport() {
        let bounds = global_commander_bounds(size(px(1000.), px(500.)), 600.);

        assert_eq!(bounds.origin.x, px(120.));
        assert_eq!(bounds.origin.y, px(72.));
        assert_eq!(bounds.size.width, px(760.));
        assert_eq!(bounds.size.height, px(408.));
    }
}

fn initials(value: &str) -> String {
    value
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}
