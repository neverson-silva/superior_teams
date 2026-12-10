use std::rc::Rc;

use gpui::{Context, FocusHandle, Render, Styled, Window, div, prelude::*, px, rgb};

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, localize_backend_text, tr},
    theme::Theme,
};

use super::{ConversationSearchResult, MessageSearchResult, PersonSearchResult, SearchCategory};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchFlyoutIntent {
    CategoryChanged(SearchCategory),
    SearchChanged(String),
    SelectPersonSearch(String),
    OpenConversation(String),
    OpenMessage {
        chat_title: String,
        message_index: usize,
    },
    ShowAll(SearchCategory),
    PositiveFeedback,
    NegativeFeedback,
    Dismissed,
}

pub struct SearchFlyoutView {
    pub theme: Theme,
    pub locale: Locale,
    pub open: bool,
    pub query: String,
    pub category: SearchCategory,
    pub people: Vec<PersonSearchResult>,
    pub recent_conversations: Vec<ConversationSearchResult>,
    pub message_results: Vec<MessageSearchResult>,
    pub last_intent: Option<SearchFlyoutIntent>,
    intent_handler: Option<Rc<dyn Fn(SearchFlyoutIntent)>>,
    category_focus_handles: Vec<FocusHandle>,
    people_focus_handles: Vec<FocusHandle>,
    conversation_focus_handles: Vec<FocusHandle>,
    show_all_focus: Option<FocusHandle>,
}

impl SearchFlyoutView {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            open: false,
            query: String::new(),
            category: SearchCategory::Messages,
            people: Vec::new(),
            recent_conversations: Vec::new(),
            message_results: Vec::new(),
            last_intent: None,
            intent_handler: None,
            category_focus_handles: Vec::new(),
            people_focus_handles: Vec::new(),
            conversation_focus_handles: Vec::new(),
            show_all_focus: None,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(SearchFlyoutIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(SearchFlyoutIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query.clone();
        if !query.trim().is_empty() {
            self.open = true;
        }
        self.emit(SearchFlyoutIntent::SearchChanged(query));
        cx.notify();
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }

    pub fn set_suggestions(
        &mut self,
        people: Vec<PersonSearchResult>,
        conversations: Vec<ConversationSearchResult>,
        messages: Vec<MessageSearchResult>,
        cx: &mut Context<Self>,
    ) {
        self.people = people;
        self.recent_conversations = conversations;
        self.message_results = messages;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<SearchFlyoutIntent> {
        self.last_intent.take()
    }

    fn emit(&mut self, intent: SearchFlyoutIntent) {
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
        self.emit(SearchFlyoutIntent::CategoryChanged(category));
        cx.notify();
    }

    fn choose_person(
        &mut self,
        name: String,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query = name.clone();
        self.category = SearchCategory::People;
        self.open = false;
        self.emit(SearchFlyoutIntent::SearchChanged(name));
        cx.notify();
    }

    fn choose_conversation(
        &mut self,
        title: String,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = false;
        self.emit(SearchFlyoutIntent::OpenConversation(title));
        cx.notify();
    }

    fn choose_message(
        &mut self,
        chat_title: String,
        message_index: usize,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = false;
        self.emit(SearchFlyoutIntent::OpenMessage {
            chat_title,
            message_index,
        });
        cx.notify();
    }

    fn show_all(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.emit(SearchFlyoutIntent::ShowAll(self.category));
        cx.notify();
    }

    fn dismiss_on_escape(
        &mut self,
        event: &gpui::KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.open = false;
            self.emit(SearchFlyoutIntent::Dismissed);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Qt `AppWindow.qml:3096` matches the concatenated
    /// `body + " " + author + " " + chatTitle` through
    /// `globalSearchTextMatches` (`AppWindow.qml:3558`), so a query may span
    /// field boundaries.
    fn matching_messages(&self) -> Vec<MessageSearchResult> {
        let query = self.query.trim().to_lowercase();
        self.message_results
            .iter()
            .filter(|message| {
                !query.is_empty()
                    && format!("{} {} {}", message.body, message.author, message.chat_title)
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect()
    }

    fn category_chip(
        &self,
        category: SearchCategory,
        index: usize,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let selected = self.category == category;
        let label = category_label(category, self.locale);
        div()
            .id(index)
            .h(px(28.))
            .px(px(10.))
            .rounded_full()
            .bg(rgb(if selected { 0x2f2f4a } else { theme.surface2 }))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&focus)
            .focusable()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(if selected {
                theme.color_rgb("textOnAccent")
            } else {
                theme.color_rgb("appText")
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event, window, cx| {
                this.choose_category(category, event, window, cx)
            }))
            .when(!selected, |chip| {
                chip.hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
            })
            .child(label)
    }
}

impl Render for SearchFlyoutView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().size(px(0.)).into_any_element();
        }
        let theme = self.theme;
        let query_empty = self.query.trim().is_empty();
        let matching_messages = self.matching_messages();
        let window_size = window.viewport_size();
        let window_width = window_size.width / px(1.);
        let window_height = window_size.height / px(1.);
        let flyout_width = (window_width - 24.0).min(620.0);
        let flyout_height = (window_height - 72.0).min(410.0);
        let categories = [
            SearchCategory::Messages,
            SearchCategory::Files,
            SearchCategory::Channels,
            SearchCategory::Groups,
            SearchCategory::Meetings,
            SearchCategory::Images,
        ];
        while self.category_focus_handles.len() < categories.len() {
            self.category_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        while self.people_focus_handles.len() < self.people.len() {
            self.people_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        while self.conversation_focus_handles.len() < self.recent_conversations.len() {
            self.conversation_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        let show_all_focus = self
            .show_all_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let mut category_chips = Vec::with_capacity(categories.len());
        for (index, category) in categories.into_iter().enumerate() {
            let focus = self.category_focus_handles[index].clone();
            category_chips.push(
                self.category_chip(category, index, focus, cx)
                    .into_any_element(),
            );
        }
        let flyout_background = theme.color_rgb("searchInputBackground");
        // Qt `GridLayout { columns: 7; columnSpacing: 4 }` inside a column
        // with 10 px side margins (`AppWindow.qml:3012-3018`). The popup
        // border takes 1 px on each side.
        let people_cell_width = ((flyout_width - 2.0 - 20.0 - 6.0 * 4.0) / 7.0)
            .floor()
            .max(0.0);
        let mut recent_suggestion_brand = theme.color("brandBright");
        recent_suggestion_brand.a = 0.2;
        let popup = div()
            .id("search-flyout")
            // Qt `Popup` consumes pointer input over its area
            // (`AppWindow.qml:2956`); rows below must not hover or click.
            .occlude()
            .absolute()
            .left(px(((window_width - flyout_width) / 2.0).max(8.0)))
            .top(px(38.))
            .w(px(flyout_width))
            .h(px(flyout_height))
            .flex()
            .flex_col()
            .rounded_b(px(8.))
            .rounded_tl(px(0.))
            .rounded_tr(px(0.))
            .border_1()
            .border_color(rgb(theme.color_rgb("divider")))
            .bg(rgb(flyout_background))
            .on_key_down(cx.listener(Self::dismiss_on_escape));
        popup
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .py(px(8.))
                    .children(category_chips),
            )
            .child(div().w_full().h(px(1.)).bg(rgb(theme.line)))
            .when(query_empty, |this| {
                let suggestions = div()
                    .mx(px(10.))
                    .mt(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .ml(px(8.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(tr(self.locale, "search.flyout.people", "Pessoas")),
                    )
                    .child(div().w_full().flex().flex_wrap().gap(px(4.)).children(
                        self.people.iter().enumerate().map(|(index, person)| {
                            let name = person.display_name.clone();
                            let focus = self.people_focus_handles[index].clone();
                            div()
                                .id(("search-person", index))
                                .w(px(people_cell_width))
                                .h(px(72.))
                                .p(px(2.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(3.))
                                .rounded(px(6.))
                                .track_focus(&focus)
                                .focusable()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.surface2)))
                                .on_click(cx.listener(move |this, event, window, cx| {
                                    this.choose_person(name.clone(), event, window, cx)
                                }))
                                .child(
                                    div()
                                        .size(px(36.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(rgb(person.tint))
                                        .border_1()
                                        .border_color(gpui::rgba(0xffffff1f))
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .child(if person.initials.is_empty() {
                                            initials(&person.display_name)
                                        } else {
                                            person.initials.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_center()
                                        .line_clamp(2)
                                        .text_size(px(10.))
                                        .text_color(rgb(theme.color_rgb("appText")))
                                        .child(person.display_name.clone()),
                                )
                        }),
                    ))
                    .child(
                        div()
                            .mt(px(7.))
                            .ml(px(8.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                self.locale,
                                "search.flyout.recent",
                                "Pesquisas recentes",
                            )),
                    )
                    .child(
                        div()
                            .ml(px(2.))
                            .mt(px(6.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                self.locale,
                                "search.flyout.recentEmpty",
                                "Suas pesquisas recentes aparecerão aqui.",
                            )),
                    );
                // Qt `ColumnLayout { Layout.topMargin: 8; spacing: 1 }`
                // lives inside the suggestion column (`AppWindow.qml:3054-3083`).
                let mut recent_rows = div().w_full().mt(px(8.)).flex().flex_col().gap(px(1.));
                {
                    for (index, row) in self.recent_conversations.iter().enumerate() {
                        let title = row.title.clone();
                        let focus = self.conversation_focus_handles[index].clone();
                        recent_rows = recent_rows.child(
                            div()
                                .id(("recent-conversation", index))
                                .w_full()
                                .h(px(40.))
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .track_focus(&focus)
                                .focusable()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.surface2)))
                                .on_click(cx.listener(move |this, event, window, cx| {
                                    this.choose_conversation(title.clone(), event, window, cx)
                                }))
                                .child(
                                    div()
                                        .size(px(28.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(recent_suggestion_brand)
                                        .child(fluent_icon("PeopleRegular", "brand", 15.0)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(px(14.))
                                                .text_color(rgb(theme.color_rgb("appText")))
                                                .truncate()
                                                .child(row.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(rgb(theme.muted))
                                                .truncate()
                                                .child(row.preview.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(row.date.clone()),
                                ),
                        );
                    }
                }
                this.child(
                    div()
                        .id("search-suggestions")
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .child(suggestions.child(recent_rows)),
                )
            })
            .when(!query_empty, |this| {
                // Qt keeps the `ScrollView` filling the popup for every
                // category; message rows exist only for `messages`
                // (`AppWindow.qml:3003-3123`).
                let mut list = div()
                    .id("search-flyout-message-list")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.));
                if self.category == SearchCategory::Messages {
                    for (index, row) in matching_messages.iter().enumerate() {
                        let theme = self.theme;
                        let chat_title = row.chat_title.clone();
                        let message_index = row.message_index;
                        let content = div()
                            .w_full()
                            .h(px(57.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .child(
                                div()
                                    .size(px(32.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(theme.color_rgb("surface3")))
                                    .child(fluent_icon("ChatRegular", "muted", 16.0)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(theme.color_rgb("appText")))
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                localize_backend_text(self.locale, &row.author),
                                                localize_backend_text(self.locale, &row.chat_title)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(theme.muted))
                                            .truncate()
                                            .child(row.body.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(format!("{} {}", row.date, row.time)),
                            );
                        list = list.child(
                            div()
                                .id(("flyout-message", index))
                                .w_full()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.surface2)))
                                .on_click(cx.listener(move |this, event, window, cx| {
                                    this.choose_message(
                                        chat_title.clone(),
                                        message_index,
                                        event,
                                        window,
                                        cx,
                                    )
                                }))
                                .child(content),
                        );
                    }
                }
                this.child(list)
            })
            .child(div().w_full().h(px(1.)).bg(theme.color("lineSoft")))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    // Qt `RowLayout` default spacing is 5 (`AppWindow.qml:3124`).
                    .gap(px(5.))
                    .px(px(12.))
                    .py(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .text_right()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                self.locale,
                                "search.flyout.feedback",
                                "Enviar comentários",
                            )),
                    )
                    .child(fluent_icon("ThumbLikeRegular", "muted", 15.0))
                    .child(fluent_icon("ThumbDislikeRegular", "muted", 15.0)),
            )
            .when(!query_empty, |this| {
                this.child(
                    // Qt Basic `Button` (`AppWindow.qml:3127-3131`): 40 px
                    // implicit height, 100 px minimum width, 6/8 px padding,
                    // square `palette.button` (surface2) background,
                    // `palette.buttonText` (appText) label and right alignment.
                    div()
                        .id("search-show-all")
                        .self_end()
                        .flex()
                        .items_center()
                        .justify_center()
                        .mr(px(10.))
                        .mb(px(8.))
                        .min_w(px(100.))
                        .h(px(40.))
                        .px(px(8.))
                        .py(px(6.))
                        .bg(rgb(theme.surface2))
                        .track_focus(&show_all_focus)
                        .focusable()
                        .text_size(px(13.))
                        .text_color(rgb(theme.color_rgb("appText")))
                        .cursor_pointer()
                        .on_click(cx.listener(Self::show_all))
                        .child(format!(
                            "{}  ›",
                            tr(
                                self.locale,
                                "search.flyout.showAll",
                                "Exibir todos os resultados",
                            )
                        )),
                )
            })
            .into_any_element()
    }
}

fn category_label(category: SearchCategory, locale: Locale) -> gpui::SharedString {
    let (key, fallback) = match category {
        SearchCategory::Messages => ("search.categories.messages", "Mensagens"),
        SearchCategory::Files => ("search.categories.files", "Arquivos"),
        SearchCategory::Channels => ("search.categories.channels", "Canais"),
        SearchCategory::Groups => ("search.categories.groups", "Chats em grupo"),
        SearchCategory::Meetings => ("search.categories.meetings", "Reuniões"),
        SearchCategory::Images => ("search.categories.images", "Imagens"),
        _ => ("search.categories.all", "Todas"),
    };
    tr(locale, key, fallback)
}

fn initials(value: &str) -> String {
    value
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}
