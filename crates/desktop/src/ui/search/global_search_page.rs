use gpui::{
    Context, Entity, FocusHandle, HighlightStyle, Render, StyledText, Window, div, prelude::*, px,
    rgb,
};
use std::{rc::Rc, sync::Arc};

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, localize_backend_text, tr},
    shared::StyledToolTip,
    teams::TeamTextField,
    theme::{Theme, ThemeVariant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchCategory {
    #[default]
    All,
    Messages,
    Files,
    People,
    Channels,
    Groups,
    Meetings,
    Images,
}

impl SearchCategory {
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Messages => "messages",
            Self::Files => "files",
            Self::People => "people",
            Self::Channels => "channels",
            Self::Groups => "groups",
            Self::Meetings => "meetings",
            Self::Images => "images",
        }
    }

    fn label(self, locale: Locale) -> gpui::SharedString {
        let (key, fallback) = match self {
            Self::All => ("search.categories.all", "Todas"),
            Self::Messages => ("search.categories.messages", "Mensagens"),
            Self::Files => ("search.categories.files", "Arquivos"),
            Self::People => ("search.categories.people", "Pessoas"),
            Self::Channels => ("search.categories.channels", "Canais"),
            Self::Groups => ("search.categories.groups", "Chats em grupo"),
            Self::Meetings => ("search.categories.meetings", "Reuniões"),
            Self::Images => ("search.categories.images", "Imagens"),
        };
        tr(locale, key, fallback)
    }
}

#[derive(Clone, Debug, Default)]
pub struct MessageSearchResult {
    pub chat_id: String,
    pub message_id: String,
    pub chat_title: String,
    pub author: String,
    pub body: String,
    pub time: String,
    pub date: String,
    pub has_attachment: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PersonSearchResult {
    pub display_name: String,
    pub conversation_title: String,
    pub role: String,
    pub initials: String,
    pub tint: u32,
    pub user_id: String,
    pub profile_photo: Option<Arc<str>>,
    pub presence: String,
}

#[derive(Clone, Debug, Default)]
pub struct ConversationSearchResult {
    pub index: usize,
    pub chat_id: String,
    pub title: String,
    pub preview: String,
    pub date: String,
    pub group: bool,
    pub meeting: bool,
    pub initials: String,
    pub tint: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommanderSuggestionResult {
    pub kind: crate::domain::search::CommanderSuggestionKind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub trailing: String,
    pub url: String,
    pub chat_id: String,
    pub message_id: String,
}

#[derive(Clone, Debug, Default)]
pub struct TeamSearchResult {
    pub name: String,
    pub tint: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ChannelSearchResult {
    pub team_name: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct FileSearchResult {
    pub file_name: String,
    pub sender: String,
    pub date: String,
    pub web_url: String,
    pub mime_type: String,
    /// `Imagem` is the Qt category value and is kept for backend compatibility.
    pub category: String,
}

#[derive(Clone, Debug, Default)]
pub struct EventSearchResult {
    pub title: String,
    pub people: String,
    pub hour: String,
    pub event_id: String,
    pub starts_at: String,
    pub date_label: String,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResults {
    pub messages: Vec<MessageSearchResult>,
    pub people: Vec<PersonSearchResult>,
    pub conversations: Vec<ConversationSearchResult>,
    pub teams: Vec<TeamSearchResult>,
    pub channels: Vec<ChannelSearchResult>,
    pub files: Vec<FileSearchResult>,
    pub events: Vec<EventSearchResult>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchIntent {
    Back,
    QueryChanged(String),
    CategoryChanged(SearchCategory),
    FiltersChanged {
        sender: String,
        after: String,
        before: String,
    },
    OpenMessage {
        chat_id: String,
        message_id: String,
        chat_title: String,
    },
    MessagePage(usize),
    PeoplePage(usize),
    FilesPage(usize),
    OpenPerson {
        display_name: String,
        user_id: String,
        role: String,
    },
    OpenFile {
        url: String,
    },
    OpenConversation {
        title: String,
    },
    OpenChannel {
        team_name: String,
        channel_name: String,
    },
    OpenMeeting {
        title: String,
        event_id: String,
        starts_at: String,
    },
}

#[derive(Clone, Copy)]
enum SearchField {
    Sender,
    After,
    Before,
}

pub struct GlobalSearchPageView {
    pub theme: Theme,
    pub locale: Locale,
    pub query: String,
    pub category: SearchCategory,
    pub sender_filter: String,
    pub after_filter: String,
    pub before_filter: String,
    pub results: SearchResults,
    message_page_offset: usize,
    next_message_page: Option<usize>,
    message_search_issue: Option<gpui::SharedString>,
    next_people_page: Option<usize>,
    next_files_page: Option<usize>,
    people_search_issue: Option<gpui::SharedString>,
    files_search_issue: Option<gpui::SharedString>,
    pub last_intent: Option<SearchIntent>,
    intent_handler: Option<Rc<dyn Fn(SearchIntent)>>,
    sender_input: Entity<TeamTextField>,
    after_input: Entity<TeamTextField>,
    before_input: Entity<TeamTextField>,
    back_focus: Option<FocusHandle>,
    category_focus_handles: Vec<FocusHandle>,
}

impl GlobalSearchPageView {
    pub fn new(cx: &mut Context<Self>, theme: Theme, locale: Locale) -> Self {
        let weak_self = cx.entity().downgrade();
        let sender_weak = weak_self.clone();
        let sender_input = cx.new(|field_cx| {
            TeamTextField::new(
                field_cx,
                theme,
                locale,
                "search.global.sender",
                "Remetente",
                "",
                None,
                30.,
                theme.color("surface2"),
                theme.line,
                true,
                move |text, app| {
                    if let Some(view) = sender_weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.update_filter(SearchField::Sender, text, cx)
                        });
                    }
                },
            )
            .with_id("global-search-sender-input")
            .with_font_size(9.)
            .with_line_height(18.)
            .without_chrome()
            .with_tab_stop(true)
        });
        let after_weak = weak_self.clone();
        let after_input = cx.new(|field_cx| {
            TeamTextField::new(
                field_cx,
                theme,
                locale,
                "search.global.from",
                "De · AAAA-MM-DD",
                "",
                None,
                30.,
                theme.color("surface2"),
                theme.line,
                true,
                move |text, app| {
                    if let Some(view) = after_weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.update_filter(SearchField::After, text, cx)
                        });
                    }
                },
            )
            .with_id("global-search-after-input")
            .with_font_size(9.)
            .with_line_height(18.)
            .without_chrome()
            .with_tab_stop(true)
            .with_digit_mask("9999-99-99")
        });
        let before_weak = weak_self;
        let before_input = cx.new(|field_cx| {
            TeamTextField::new(
                field_cx,
                theme,
                locale,
                "search.global.to",
                "Até · AAAA-MM-DD",
                "",
                None,
                30.,
                theme.color("surface2"),
                theme.line,
                true,
                move |text, app| {
                    if let Some(view) = before_weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.update_filter(SearchField::Before, text, cx)
                        });
                    }
                },
            )
            .with_id("global-search-before-input")
            .with_font_size(9.)
            .with_line_height(18.)
            .without_chrome()
            .with_tab_stop(true)
            .with_digit_mask("9999-99-99")
        });
        Self {
            theme,
            locale,
            query: String::new(),
            category: SearchCategory::All,
            sender_filter: String::new(),
            after_filter: String::new(),
            before_filter: String::new(),
            results: SearchResults::default(),
            message_page_offset: 0,
            next_message_page: None,
            message_search_issue: None,
            next_people_page: None,
            next_files_page: None,
            people_search_issue: None,
            files_search_issue: None,
            last_intent: None,
            intent_handler: None,
            sender_input,
            after_input,
            before_input,
            back_focus: None,
            category_focus_handles: Vec::new(),
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(SearchIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(SearchIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.emit_intent(SearchIntent::QueryChanged(self.query.clone()));
        cx.notify();
    }

    pub fn set_results(&mut self, results: SearchResults, cx: &mut Context<Self>) {
        self.results = results;
        cx.notify();
    }

    pub(crate) fn set_message_page(
        &mut self,
        items: Vec<MessageSearchResult>,
        offset: usize,
        next: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.results.messages = items;
        self.message_page_offset = offset;
        self.next_message_page = next;
        self.message_search_issue = None;
        cx.notify();
    }

    pub(crate) fn set_message_search_issue(
        &mut self,
        issue: gpui::SharedString,
        cx: &mut Context<Self>,
    ) {
        self.message_search_issue = Some(issue);
        cx.notify();
    }

    pub(crate) fn reset_graph_search(&mut self, people: bool, files: bool, cx: &mut Context<Self>) {
        if people {
            self.results.people.clear();
            self.next_people_page = None;
            self.people_search_issue = None;
        }
        if files {
            self.results.files.clear();
            self.next_files_page = None;
            self.files_search_issue = None;
        }
        cx.notify();
    }

    pub(crate) fn set_people_search_page(
        &mut self,
        items: Vec<PersonSearchResult>,
        offset: usize,
        next: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if offset == 0 {
            self.results.people = items;
        } else {
            self.results.people.extend(items);
        }
        self.next_people_page = next;
        self.people_search_issue = None;
        cx.notify();
    }

    pub(crate) fn set_files_search_page(
        &mut self,
        items: Vec<FileSearchResult>,
        offset: usize,
        next: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if offset == 0 {
            self.results.files = items;
        } else {
            self.results.files.extend(items);
        }
        self.next_files_page = next;
        self.files_search_issue = None;
        cx.notify();
    }

    pub(crate) fn set_people_search_issue(
        &mut self,
        issue: gpui::SharedString,
        cx: &mut Context<Self>,
    ) {
        self.people_search_issue = Some(issue);
        cx.notify();
    }

    pub(crate) fn set_files_search_issue(
        &mut self,
        issue: gpui::SharedString,
        cx: &mut Context<Self>,
    ) {
        self.files_search_issue = Some(issue);
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<SearchIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: SearchIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn set_category(
        &mut self,
        category: SearchCategory,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.category = category;
        self.emit_intent(SearchIntent::CategoryChanged(category));
        cx.notify();
    }

    fn update_filter(&mut self, field: SearchField, value: String, cx: &mut Context<Self>) {
        match field {
            SearchField::Sender => self.sender_filter = value,
            SearchField::After => self.after_filter = value,
            SearchField::Before => self.before_filter = value,
        }
        self.emit_intent(SearchIntent::FiltersChanged {
            sender: self.sender_filter.clone(),
            after: self.after_filter.clone(),
            before: self.before_filter.clone(),
        });
        cx.notify();
    }

    fn matches_text(&self, value: &str) -> bool {
        let query = self.query.trim().to_lowercase();
        !query.is_empty() && value.to_lowercase().contains(&query)
    }

    fn group_result_count(&self) -> usize {
        self.results
            .conversations
            .iter()
            .filter(|row| row.group && self.matches_text(&row.title))
            .count()
    }

    fn counts(&self) -> [usize; 7] {
        let message_count = self.results.messages.len();
        let people_count = self
            .results
            .people
            .iter()
            .filter(|row| self.matches_text(&format!("{} {}", row.display_name, row.role)))
            .count();
        let group_count = self
            .results
            .conversations
            .iter()
            .filter(|row| row.group && self.matches_text(&format!("{} {}", row.title, row.preview)))
            .count();
        let channel_count = self
            .results
            .teams
            .iter()
            .filter(|team| self.matches_text(&team.name))
            .count()
            + self
                .results
                .teams
                .iter()
                .map(|team| {
                    self.results
                        .channels
                        .iter()
                        .filter(|channel| {
                            channel.team_name == team.name
                                && self.matches_text(&format!(
                                    "{} {}",
                                    channel.team_name, channel.name
                                ))
                        })
                        .count()
                })
                .sum::<usize>();
        let file_count = self
            .results
            .files
            .iter()
            .filter(|file| {
                let eligible = match self.category {
                    SearchCategory::All => true,
                    SearchCategory::Files => file.category != "Imagem",
                    SearchCategory::Images => file.category == "Imagem",
                    _ => false,
                };
                eligible && self.matches_text(&file.file_name)
            })
            .count();
        let meeting_count = self
            .results
            .events
            .iter()
            .filter(|event| self.matches_text(&event.title) || self.matches_text(&event.people))
            .count();
        [
            message_count,
            people_count,
            group_count,
            channel_count,
            file_count,
            meeting_count,
            self.results.conversations.len(),
        ]
    }

    fn category_chip(
        &self,
        category: SearchCategory,
        index: usize,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.category == category;
        let theme = self.theme;
        let label = category.label(self.locale);
        // Qt Basic `Button { highlighted; font.pixelSize: 9 }`
        // (`GlobalSearchPage.qml:112`): 100x40 implicit size, 6/8 px padding,
        // square background, regular weight, arrow cursor and
        // `palette.buttonText` (appText) when not highlighted.
        div()
            .id(index)
            .flex_none()
            .min_w(px(100.))
            .h(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .px(px(8.))
            .py(px(6.))
            .track_focus(&focus)
            .focusable()
            .cursor_pointer()
            // Qt's highlighted Basic Button uses `palette.dark`, not the brand accent.
            .bg(rgb(if selected {
                palette_dark(theme)
            } else {
                theme.surface2
            }))
            .text_size(px(9.))
            .text_color(rgb(if selected {
                theme.color_rgb("textOnAccent")
            } else {
                theme.color_rgb("appText")
            }))
            .on_click(cx.listener(move |this, event, window, cx| {
                this.set_category(category, event, window, cx)
            }))
            .child(label)
    }

    /// Qt Basic `TextField` (`GlobalSearchPage.qml:118-120`): 40 px implicit
    /// height, `palette.base` (surface1) square background, 10/6 px
    /// horizontal padding and a `palette.highlight` (brand) border while
    /// focused.
    fn field(
        &self,
        input: Entity<TeamTextField>,
        width: f32,
        id: &'static str,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let focused = input.read(cx).is_focused(window);
        div()
            .id(id)
            .flex_none()
            .w(px(width))
            .h(px(40.))
            .flex()
            .items_center()
            .pl(px(10.))
            .pr(px(6.))
            .bg(rgb(theme.color_rgb("surface1")))
            .border_1()
            .when(focused, |field| field.border_2())
            .border_color(rgb(if focused { theme.brand } else { theme.line }))
            .child(input)
    }

    fn sync_inputs(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme;
        let locale = self.locale;
        let sender = self.sender_filter.clone();
        let after = self.after_filter.clone();
        let before = self.before_filter.clone();
        let sender_placeholder = tr(locale, "search.global.sender", "Remetente").to_string();
        let after_placeholder = format!("{} · AAAA-MM-DD", tr(locale, "search.global.from", "De"));
        let before_placeholder = format!("{} · AAAA-MM-DD", tr(locale, "search.global.to", "Até"));
        self.sender_input.update(cx, |field, cx| {
            field.set_text(sender, cx);
            field.set_theme_locale(theme, locale, cx);
            field.configure(true, None, Some(sender_placeholder), cx);
        });
        self.after_input.update(cx, |field, cx| {
            field.set_text(after, cx);
            field.set_theme_locale(theme, locale, cx);
            field.configure(true, None, Some(after_placeholder), cx);
        });
        self.before_input.update(cx, |field, cx| {
            field.set_text(before, cx);
            field.set_theme_locale(theme, locale, cx);
            field.configure(true, None, Some(before_placeholder), cx);
        });
    }

    fn intent_row(
        &self,
        intent: SearchIntent,
        child: impl IntoElement,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        div()
            .id(index)
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.color_rgb("chatList")))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.emit_intent(intent.clone());
                cx.notify();
            }))
            .child(child)
    }

    /// Qt section headers use `Layout.topMargin` 8 for messages and 12 for
    /// the other groups (`GlobalSearchPage.qml:128-223`).
    fn section_title(
        &self,
        key: &'static str,
        fallback: &'static str,
        top_margin: f32,
    ) -> impl IntoElement {
        div()
            .mt(px(top_margin))
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(self.theme.color_rgb("appText")))
            .child(tr(self.locale, key, fallback))
    }

    fn highlighted_body(&self, value: &str) -> impl IntoElement {
        let value = localize_backend_text(self.locale, value);
        let value = value.as_str();
        let terms = self
            .query
            .split_whitespace()
            .filter(|term| !term.is_empty())
            .collect::<Vec<_>>();
        let mut lower = String::new();
        let mut source_spans = Vec::new();
        for (start, character) in value.char_indices() {
            let end = start + character.len_utf8();
            let folded = character.to_lowercase().collect::<String>();
            let folded_bytes = folded.len();
            lower.push_str(&folded);
            source_spans.extend(std::iter::repeat((start, end)).take(folded_bytes));
        }
        let mut ranges = Vec::new();
        for term in terms {
            let term_lower = term.to_lowercase();
            let mut from = 0;
            while let Some(offset) = lower[from..].find(&term_lower) {
                let lower_start = from + offset;
                let lower_end = lower_start + term_lower.len();
                if lower_start < source_spans.len() && lower_end > lower_start {
                    ranges.push((source_spans[lower_start].0, source_spans[lower_end - 1].1));
                }
                from = lower_end;
                if from >= lower.len() {
                    break;
                }
            }
        }
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for range in ranges {
            if let Some(last) = merged.last_mut() {
                if range.0 <= last.1 {
                    last.1 = last.1.max(range.1);
                    continue;
                }
            }
            merged.push(range);
        }
        // Qt renders one rich-text run per match with
        // `background-color: warningSubtle; color: inherit`, wrapped and
        // elided after two lines (`GlobalSearchPage.qml:82-90,142`).
        let theme = self.theme;
        let highlight = HighlightStyle {
            background_color: Some(theme.color("warningSubtle").into()),
            ..HighlightStyle::default()
        };
        div()
            .w_full()
            .line_clamp(2)
            .text_ellipsis()
            .text_size(px(10.))
            .text_color(rgb(theme.color_rgb("appText")))
            .child(
                StyledText::new(value.to_owned()).with_highlights(
                    merged
                        .into_iter()
                        .map(|(start, end)| (start..end, highlight)),
                ),
            )
    }
}

impl Render for GlobalSearchPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.global_search");
        self.sync_inputs(cx);
        let theme = self.theme;
        let locale = self.locale;
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let counts = self.counts();
        let visible_count = match self.category {
            SearchCategory::All => {
                counts[0] + counts[1] + counts[2] + counts[3] + counts[4] + counts[5]
            }
            SearchCategory::Messages => counts[0],
            SearchCategory::Files => counts[4],
            SearchCategory::Images => counts[4],
            SearchCategory::People => counts[1],
            SearchCategory::Channels => counts[3],
            SearchCategory::Groups => counts[2],
            SearchCategory::Meetings => counts[5],
        };
        let categories = [
            SearchCategory::All,
            SearchCategory::Messages,
            SearchCategory::Files,
            SearchCategory::People,
            SearchCategory::Channels,
            SearchCategory::Groups,
            SearchCategory::Meetings,
            SearchCategory::Images,
        ];
        while self.category_focus_handles.len() < categories.len() {
            self.category_focus_handles
                .push(cx.focus_handle().tab_stop(true));
        }
        let mut category_chips = Vec::with_capacity(categories.len());
        for (index, category) in categories.into_iter().enumerate() {
            let focus = self.category_focus_handles[index].clone();
            category_chips.push(
                self.category_chip(category, index, focus, cx)
                    .into_any_element(),
            );
        }
        let back_focus = self
            .back_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let show_message_filters = matches!(
            self.category,
            SearchCategory::All | SearchCategory::Messages
        );
        let search_empty = self.query.trim().is_empty();
        let no_results_group_count = self.group_result_count();
        let empty_result_count = match self.category {
            SearchCategory::All => {
                counts[0] + counts[1] + no_results_group_count + counts[3] + counts[4] + counts[5]
            }
            SearchCategory::Groups => no_results_group_count,
            _ => visible_count,
        };
        let empty_query_hint = format!("{}…", tr(self.locale, "search.flyout.search", "Pesquisar"));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.color_rgb("appBg")))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .child(
                div()
                    .w_full()
                    .h(px(68.))
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .px(px(20.))
                    .bg(rgb(theme.color_rgb("chatList")))
                    .child(
                        div()
                            // Qt Basic `ToolButton` (`GlobalSearchPage.qml:102`):
                            // 40x40, no hover background, arrow cursor.
                            .id("search-back")
                            .flex_none()
                            .size(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .track_focus(&back_focus)
                            .focusable()
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        theme,
                                        tr(locale, "search.global.back", "Voltar"),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_intent(SearchIntent::Back);
                                cx.notify();
                            }))
                            .child(fluent_icon("ArrowLeftRegular", icon_tone(theme), 18.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        self.locale,
                                        "search.global.results",
                                        "Resultados da pesquisa",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.color_rgb("appText")))
                                    .truncate()
                                    .child(if search_empty {
                                        tr(
                                            self.locale,
                                            "search.global.results",
                                            "Resultados da pesquisa",
                                        )
                                    } else {
                                        self.query.clone().into()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(self.category.label(self.locale)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(48.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(20.))
                    .children(category_chips),
            )
            .when(show_message_filters, |this| {
                this.child(
                    div()
                        .w_full()
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .px(px(20.))
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(rgb(theme.muted))
                                .child(tr(self.locale, "search.global.filterBy", "Filtrar por")),
                        )
                        .child(self.field(
                            self.sender_input.clone(),
                            130.,
                            "sender-filter",
                            window,
                            cx,
                        ))
                        .child(self.field(
                            self.after_input.clone(),
                            115.,
                            "date-after-filter",
                            window,
                            cx,
                        ))
                        .child(self.field(
                            self.before_input.clone(),
                            115.,
                            "date-before-filter",
                            window,
                            cx,
                        )),
                )
            })
            .child(div().w_full().h(px(1.)).bg(rgb(theme.line)))
            .child(
                div()
                    .id("global-search-results")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(20.))
                    .when(search_empty, |this| {
                        this.child(
                            div()
                                .mt(px(20.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(empty_query_hint),
                        )
                    })
                    .when(
                        !search_empty
                            && empty_result_count == 0
                            && self.message_search_issue.is_none()
                            && self.people_search_issue.is_none()
                            && self.files_search_issue.is_none(),
                        |this| {
                            this.child(
                                div()
                                    .mt(px(20.))
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(
                                        tr(
                                            self.locale,
                                            "search.global.noResults",
                                            "Nenhum resultado em {category}.",
                                        )
                                        .to_string()
                                        .replace(
                                            "{category}",
                                            &self
                                                .category
                                                .label(self.locale)
                                                .to_string()
                                                .to_lowercase(),
                                        ),
                                    ),
                            )
                        },
                    )
                    .when(
                        (counts[0] > 0
                            || self.message_page_offset > 0
                            || self.message_search_issue.is_some())
                            && matches!(
                                self.category,
                                SearchCategory::All | SearchCategory::Messages
                            ),
                        |this| {
                            let mut this = this.child(self.section_title(
                                "search.global.messages",
                                "Mensagens",
                                8.,
                            ));
                            for (index, row) in self.results.messages.iter().enumerate() {
                                let theme = self.theme;
                                let content =
                                    div()
                                        .w_full()
                                        .h(px(91.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(5.))
                                        .p(px(10.))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .justify_between()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .text_size(px(9.))
                                                        .text_color(rgb(theme.muted))
                                                        .truncate()
                                                        .child(localize_backend_text(
                                                            self.locale,
                                                            &row.chat_title,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(8.))
                                                        .text_color(rgb(theme.muted))
                                                        .child(format!(
                                                            "{} · {}",
                                                            row.date, row.time
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .items_center()
                                                .gap(px(9.))
                                                .child(
                                                    div()
                                                        .size(px(30.))
                                                        .rounded_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .bg(rgb(
                                                            theme.color_rgb("channelAvatarDefault")
                                                        ))
                                                        .text_size(px(8.))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(rgb(
                                                            theme.color_rgb("textOnAccent")
                                                        ))
                                                        .child(initials(&row.author)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.))
                                                        .child(
                                                            div()
                                                                .text_size(px(9.))
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .text_color(rgb(
                                                                    theme.color_rgb("appText")
                                                                ))
                                                                .child(localize_backend_text(
                                                                    self.locale,
                                                                    &row.author,
                                                                )),
                                                        )
                                                        .child(self.highlighted_body(
                                                            &localize_backend_text(
                                                                self.locale,
                                                                &row.body,
                                                            ),
                                                        )),
                                                )
                                                .when(row.has_attachment, |this| {
                                                    this.child(fluent_icon(
                                                        "AttachRegular",
                                                        "muted",
                                                        15.,
                                                    ))
                                                }),
                                        );
                                let intent = SearchIntent::OpenMessage {
                                    chat_id: row.chat_id.clone(),
                                    message_id: row.message_id.clone(),
                                    chat_title: row.chat_title.clone(),
                                };
                                this = this.child(self.intent_row(intent, content, index, cx));
                            }
                            if let Some(issue) = &self.message_search_issue {
                                this = this.child(
                                    div().text_color(rgb(self.theme.muted)).child(issue.clone()),
                                );
                            }
                            if self.message_page_offset > 0 {
                                let previous = self.message_page_offset.saturating_sub(
                                    crate::application::message_engine::GLOBAL_SEARCH_PAGE_SIZE,
                                );
                                this = this.child(self.intent_row(
                                    SearchIntent::MessagePage(previous),
                                    div().child(tr(self.locale, "search.global.back", "Voltar")),
                                    self.results.messages.len(),
                                    cx,
                                ));
                            }
                            if let Some(next) = self.next_message_page {
                                this = this.child(self.intent_row(
                                    SearchIntent::MessagePage(next),
                                    div().child(tr(
                                        self.locale,
                                        "search.global.loadMore",
                                        "Carregar mais mensagens",
                                    )),
                                    self.results.messages.len() + 1,
                                    cx,
                                ));
                            }
                            this
                        },
                    )
                    .when(
                        (counts[1] > 0
                            || self.people_search_issue.is_some()
                            || self.next_people_page.is_some())
                            && matches!(
                                self.category,
                                SearchCategory::All | SearchCategory::People
                            ),
                        |this| {
                            let mut this = this.child(self.section_title(
                                "search.global.people",
                                "Pessoas",
                                12.,
                            ));
                            for (index, row) in self
                                .results
                                .people
                                .iter()
                                .filter(|row| {
                                    self.matches_text(&format!("{} {}", row.display_name, row.role))
                                })
                                .enumerate()
                            {
                                let content = div()
                                    .w_full()
                                    .h(px(58.))
                                    .flex()
                                    .items_center()
                                    .gap(px(9.))
                                    .pl(px(11.))
                                    .pr(px(10.))
                                    .child(
                                        div()
                                            .size(px(34.))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(rgb(if row.tint == 0 {
                                                theme.avatar_palette_color(0)
                                            } else {
                                                row.tint
                                            }))
                                            .text_size(px(9.))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                                            .child(if row.initials.is_empty() {
                                                initials(&row.display_name)
                                            } else {
                                                row.initials.clone()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme.color_rgb("appText")))
                                                    .child(row.display_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(9.))
                                                    .text_color(rgb(theme.muted))
                                                    .truncate()
                                                    .child(row.role.clone()),
                                            ),
                                    )
                                    .child(fluent_icon("PersonRegular", "muted", 15.));
                                this = this.child(self.intent_row(
                                    SearchIntent::OpenPerson {
                                        display_name: row.display_name.clone(),
                                        user_id: row.user_id.clone(),
                                        role: row.role.clone(),
                                    },
                                    content,
                                    1000 + index,
                                    cx,
                                ));
                            }
                            if let Some(issue) = &self.people_search_issue {
                                this = this.child(
                                    div()
                                        .px(px(12.))
                                        .py(px(5.))
                                        .text_size(px(9.))
                                        .text_color(rgb(theme.muted))
                                        .child(issue.clone()),
                                );
                            }
                            if let Some(next) = self.next_people_page {
                                this = this.child(self.intent_row(
                                    SearchIntent::PeoplePage(next),
                                    div().child(tr(
                                        self.locale,
                                        "search.global.loadMorePeople",
                                        "Carregar mais pessoas",
                                    )),
                                    self.results.people.len() + 1000,
                                    cx,
                                ));
                            }
                            this
                        },
                    )
                    .when(
                        counts[2] > 0
                            && matches!(
                                self.category,
                                SearchCategory::All | SearchCategory::Groups
                            ),
                        |this| {
                            let mut this = this.child(self.section_title(
                                "search.global.groupChats",
                                "Chats em grupo",
                                12.,
                            ));
                            for (index, row) in self
                                .results
                                .conversations
                                .iter()
                                .filter(|row| {
                                    row.group
                                        && self
                                            .matches_text(&format!("{} {}", row.title, row.preview))
                                })
                                .enumerate()
                            {
                                let content = div()
                                    .w_full()
                                    .h(px(60.))
                                    .flex()
                                    .items_center()
                                    .gap(px(9.))
                                    .pl(px(11.))
                                    .pr(px(10.))
                                    .child(
                                        div()
                                            .size(px(31.))
                                            .rounded(px(8.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(rgb(theme.color_rgb("calendarEventBusy")))
                                            .text_size(px(8.))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                                            .child(initials(&row.title)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme.color_rgb("appText")))
                                                    .child(localize_backend_text(
                                                        self.locale,
                                                        &row.title,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(9.))
                                                    .text_color(rgb(theme.muted))
                                                    .truncate()
                                                    .child(localize_backend_text(
                                                        self.locale,
                                                        &row.preview,
                                                    )),
                                            ),
                                    )
                                    .child(fluent_icon(
                                        if row.group {
                                            "PeopleRegular"
                                        } else {
                                            "PersonRegular"
                                        },
                                        "muted",
                                        15.,
                                    ));
                                this = this.child(self.intent_row(
                                    SearchIntent::OpenConversation {
                                        title: row.title.clone(),
                                    },
                                    content,
                                    2000 + index,
                                    cx,
                                ));
                            }
                            this
                        },
                    )
                    .when(
                        counts[3] > 0
                            && matches!(
                                self.category,
                                SearchCategory::All | SearchCategory::Channels
                            ),
                        |this| {
                            let mut this = this.child(self.section_title(
                                "search.categories.channels",
                                "Canais",
                                12.,
                            ));
                            // Qt groups each team card with its own channels in a
                            // `ColumnLayout { spacing: 3 }` (`GlobalSearchPage.qml:183-209`).
                            let mut channel_id = 0usize;
                            for (team_index, team) in self.results.teams.iter().enumerate() {
                                let team_matches = self.matches_text(&team.name);
                                let matching_channels = self
                                    .results
                                    .channels
                                    .iter()
                                    .filter(|channel| {
                                        channel.team_name == team.name
                                            && self.matches_text(&format!(
                                                "{} {}",
                                                channel.team_name, channel.name
                                            ))
                                    })
                                    .collect::<Vec<_>>();
                                if !team_matches && matching_channels.is_empty() {
                                    continue;
                                }
                                let mut group = div().w_full().flex().flex_col().gap(px(3.));
                                if team_matches {
                                    let content = div()
                                        .w_full()
                                        .h(px(48.))
                                        .flex()
                                        .items_center()
                                        .gap(px(9.))
                                        .pl(px(11.))
                                        .child(
                                            div()
                                                .size(px(28.))
                                                .rounded(px(7.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(rgb(if team.tint == 0 {
                                                    theme.avatar_palette_color(0)
                                                } else {
                                                    team.tint
                                                }))
                                                .text_size(px(10.))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(theme.color_rgb("textOnAccent")))
                                                .child(
                                                    team.name
                                                        .chars()
                                                        .next()
                                                        .unwrap_or('?')
                                                        .to_string(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_size(px(10.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme.color_rgb("appText")))
                                                .child(team.name.clone()),
                                        )
                                        .child(fluent_icon("PeopleTeamRegular", "muted", 15.));
                                    group = group.child(
                                        div()
                                            .id(3000 + team_index)
                                            .w_full()
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(rgb(theme.line))
                                            .bg(rgb(theme.color_rgb("chatList")))
                                            .child(content),
                                    );
                                }
                                for channel in matching_channels {
                                    let content = div()
                                        .w_full()
                                        .h(px(40.))
                                        .flex()
                                        .items_center()
                                        .gap(px(9.))
                                        .pl(px(15.))
                                        .child(fluent_icon("NumberSymbolRegular", "muted", 14.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(theme.color_rgb("appText")))
                                                        .child(channel.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(8.))
                                                        .text_color(rgb(theme.muted))
                                                        .child(channel.team_name.clone()),
                                                ),
                                        );
                                    let intent = SearchIntent::OpenChannel {
                                        team_name: channel.team_name.clone(),
                                        channel_name: channel.name.clone(),
                                    };
                                    group = group.child(
                                        div()
                                            .id(4000 + channel_id)
                                            .w_full()
                                            .rounded(px(7.))
                                            .border_1()
                                            .border_color(rgb(theme.line))
                                            .bg(rgb(theme.color_rgb("chatList")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.emit_intent(intent.clone());
                                                cx.notify();
                                            }))
                                            .child(content),
                                    );
                                    channel_id += 1;
                                }
                                this = this.child(group);
                            }
                            this
                        },
                    )
                    .when(
                        (counts[4] > 0
                            || self.files_search_issue.is_some()
                            || self.next_files_page.is_some())
                            && matches!(
                                self.category,
                                SearchCategory::All
                                    | SearchCategory::Files
                                    | SearchCategory::Images
                            ),
                        |this| {
                            let (section_key, section_label) =
                                if self.category == SearchCategory::Images {
                                    ("search.categories.images", "Imagens")
                                } else {
                                    ("search.categories.files", "Arquivos")
                                };
                            let mut this =
                                this.child(self.section_title(section_key, section_label, 12.));
                            for (index, row) in self
                                .results
                                .files
                                .iter()
                                .filter(|file| {
                                    let eligible = match self.category {
                                        SearchCategory::All => true,
                                        SearchCategory::Files => file.category != "Imagem",
                                        SearchCategory::Images => file.category == "Imagem",
                                        _ => false,
                                    };
                                    eligible && self.matches_text(&file.file_name)
                                })
                                .enumerate()
                            {
                                let content = div()
                                    .w_full()
                                    .h(px(52.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .pl(px(10.))
                                    .child(fluent_icon(
                                        if row.category == "Imagem" {
                                            "ImageAddRegular"
                                        } else {
                                            "DocumentRegular"
                                        },
                                        "brand",
                                        16.,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(theme.color_rgb("appText")))
                                                    .truncate()
                                                    .child(row.file_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(8.))
                                                    .text_color(rgb(theme.muted))
                                                    .child(format!(
                                                        "{} · {}",
                                                        row.sender, row.date
                                                    )),
                                            ),
                                    );
                                this = this.child(self.intent_row(
                                    SearchIntent::OpenFile {
                                        url: row.web_url.clone(),
                                    },
                                    content,
                                    5000 + index,
                                    cx,
                                ));
                            }
                            if let Some(issue) = &self.files_search_issue {
                                this = this.child(
                                    div()
                                        .px(px(12.))
                                        .py(px(5.))
                                        .text_size(px(9.))
                                        .text_color(rgb(theme.muted))
                                        .child(issue.clone()),
                                );
                            }
                            if let Some(next) = self.next_files_page {
                                this = this.child(self.intent_row(
                                    SearchIntent::FilesPage(next),
                                    div().child(tr(
                                        self.locale,
                                        "search.global.loadMoreFiles",
                                        "Carregar mais arquivos",
                                    )),
                                    self.results.files.len() + 5000,
                                    cx,
                                ));
                            }
                            this
                        },
                    )
                    .when(
                        counts[5] > 0
                            && matches!(
                                self.category,
                                SearchCategory::All | SearchCategory::Meetings
                            ),
                        |this| {
                            let mut this = this.child(self.section_title(
                                "search.categories.meetings",
                                "Reuniões",
                                12.,
                            ));
                            for (index, row) in self
                                .results
                                .events
                                .iter()
                                .filter(|event| {
                                    self.matches_text(&event.title)
                                        || self.matches_text(&event.people)
                                })
                                .enumerate()
                            {
                                let content = div()
                                    .w_full()
                                    .h(px(54.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .pl(px(11.))
                                    .child(fluent_icon("CalendarMonthRegular", "brand", 17.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme.color_rgb("appText")))
                                                    .child(localize_backend_text(
                                                        self.locale,
                                                        &row.title,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(8.))
                                                    .text_color(rgb(theme.muted))
                                                    .truncate()
                                                    .child(format!(
                                                        "{} · {}{}",
                                                        row.date_label,
                                                        row.hour,
                                                        if row.people.is_empty() {
                                                            String::new()
                                                        } else {
                                                            format!(" · {}", row.people)
                                                        }
                                                    )),
                                            ),
                                    );
                                let intent = SearchIntent::OpenMeeting {
                                    title: row.title.clone(),
                                    event_id: row.event_id.clone(),
                                    starts_at: row.starts_at.clone(),
                                };
                                this =
                                    this.child(self.intent_row(intent, content, 6000 + index, cx));
                            }
                            this
                        },
                    )
                    .child(div().h(px(18.))),
            )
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

// Approximate Qt's inherited `palette.dark` role as a 150%-darker `palette.button`.
fn palette_dark(theme: Theme) -> u32 {
    let button = theme.color_rgb("surface2");
    let darker = |shift: u32| (((button >> shift) & 0xff) * 2 / 3) << shift;
    darker(16) | darker(8) | darker(0)
}

fn icon_tone(theme: Theme) -> &'static str {
    if theme.variant == ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}
