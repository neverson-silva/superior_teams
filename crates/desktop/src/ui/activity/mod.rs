use std::rc::Rc;

use chrono::{DateTime, Local, Utc};
use gpui::{
    AnyElement, Context, InteractiveElement, Render, SharedString, Window, div, prelude::*, px, rgb,
};

use crate::{
    application::activity_badge::{ActivityBadgeItem, ActivityFeedSnapshot},
    ui::{
        i18n::{Locale, tr, tr_args},
        theme::Theme,
    },
};

#[derive(Clone, Debug)]
pub enum ActivityFeedIntent {
    OpenMessage {
        chat_id: String,
        message_id: String,
        chat_title: Option<String>,
    },
}

type IntentHandler = Rc<dyn Fn(ActivityFeedIntent)>;

pub struct ActivityFeedView {
    theme: Theme,
    locale: Locale,
    snapshot: ActivityFeedSnapshot,
    selected_message_id: Option<String>,
    active_filters: [bool; 3],
    list_state: gpui::ListState,
    on_intent: Option<IntentHandler>,
}

impl ActivityFeedView {
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        on_intent: impl Fn(ActivityFeedIntent) + 'static,
    ) -> Self {
        Self {
            theme,
            locale,
            snapshot: ActivityFeedSnapshot::default(),
            selected_message_id: None,
            active_filters: [false; 3],
            list_state: gpui::ListState::new(0, gpui::ListAlignment::Top, px(90.)),
            on_intent: Some(Rc::new(on_intent)),
        }
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        self.theme = theme;
        self.locale = locale;
        cx.notify();
    }

    pub fn set_snapshot(&mut self, snapshot: ActivityFeedSnapshot, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.activity.mod.set_snapshot");
        self.snapshot = snapshot;
        self.select_first(cx);
        self.list_state.reset(self.visible_items().len());
        cx.notify();
    }

    pub fn select_first(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.activity.mod.select_first");
        self.selected_message_id = self
            .visible_items()
            .first()
            .map(|item| item.message_id.clone());
        cx.notify();
    }

    fn visible_items(&self) -> Vec<&ActivityBadgeItem> {
        self.snapshot
            .items
            .iter()
            .filter(|item| self.matches_filters(item))
            .collect()
    }

    fn matches_filters(&self, item: &ActivityBadgeItem) -> bool {
        let enabled = self.active_filters.iter().any(|active| *active);
        if !enabled {
            return true;
        }
        (!self.active_filters[0] || !self.snapshot.is_read(item))
            && (!self.active_filters[1] || is_mention(item))
            && (!self.active_filters[2] || is_brand_mention(item))
    }

    fn toggle_filter(&mut self, index: usize, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.activity.mod.toggle_filter");
        self.active_filters[index] = !self.active_filters[index];
        let visible_ids = self
            .visible_items()
            .into_iter()
            .map(|item| item.message_id.clone())
            .collect::<Vec<_>>();
        if self
            .selected_message_id
            .as_ref()
            .is_none_or(|selected| !visible_ids.iter().any(|id| id == selected))
        {
            self.selected_message_id = visible_ids.first().cloned();
        }
        self.list_state.reset(visible_ids.len());
        cx.notify();
    }

    fn emit(&self, intent: ActivityFeedIntent) {
        if let Some(handler) = &self.on_intent {
            handler(intent);
        }
    }

    fn render_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let filter_labels = [
            tr(self.locale, "activity.unread", "Não lido"),
            tr(self.locale, "activity.mentions", "@Menções"),
            tr(self.locale, "activity.brandMentions", "Menções de marca"),
        ];
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(self.theme.line))
            .children(filter_labels.into_iter().enumerate().map(|(index, label)| {
                let active = self.active_filters[index];
                div()
                    .id(SharedString::from(format!("activity-filter-{index}")))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(if active {
                        self.theme.brand
                    } else {
                        self.theme.line
                    }))
                    .bg(rgb(if active {
                        self.theme.surface2
                    } else {
                        self.theme.surface
                    }))
                    .text_size(px(11.))
                    .text_color(rgb(self.theme.text))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(self.theme.surface2)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_filter(index, cx)))
            }))
            .into_any_element()
    }

    fn render_item_row(
        &self,
        item: ActivityBadgeItem,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _profile = crate::dev_profiling::profile_scope("ui.activity.row");
        let id = item.message_id.clone();
        let actor = activity_actor(&item);
        let caption = activity_caption(self.locale, &item);
        let preview = if item.preview.trim().is_empty() {
            tr(
                self.locale,
                "activity.noPreview",
                "Prévia da mensagem indisponível",
            )
            .to_string()
        } else {
            item.preview.clone()
        };
        let topic = item.thread_topic.as_deref().unwrap_or_default().trim();
        let unread = !self.snapshot.is_read(&item);
        let time = activity_time(item.timestamp_ms);
        let theme = self.theme;

        div()
            .id(SharedString::from(format!("activity-row-{id}")))
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(if selected {
                theme.surface2
            } else {
                theme.background
            }))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme.surface)))
            .child(avatar(&actor, theme, 34.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text))
                                    .line_clamp(2)
                                    .child(caption),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(time),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .line_clamp(2)
                            .child(preview),
                    )
                    .when(!topic.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted2))
                                .line_clamp(1)
                                .child(topic.to_owned()),
                        )
                    }),
            )
            .when(unread, |row| {
                row.child(
                    div()
                        .size(px(7.))
                        .mt(px(5.))
                        .rounded_full()
                        .bg(rgb(theme.brand)),
                )
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_message_id = Some(id.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_detail(
        &self,
        item: Option<ActivityBadgeItem>,
        round_bottom_right: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let Some(item) = item else {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .size_full()
                .bg(rgb(theme.background))
                .when(round_bottom_right, |root| {
                    root.rounded_br(px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS))
                })
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .max_w(px(340.))
                        .text_center()
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .child(tr(
                                    locale,
                                    "activity.detailEmptyTitle",
                                    "Selecione uma atividade",
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "activity.detailEmptyBody",
                                    "Escolha um item à esquerda para ver a mensagem relacionada.",
                                )),
                        ),
                )
                .into_any_element();
        };

        let actor = activity_actor(&item);
        let caption = activity_caption(locale, &item);
        let title = item
            .thread_topic
            .as_deref()
            .filter(|topic| !topic.trim().is_empty())
            .map(|topic| SharedString::from(topic.to_owned()))
            .unwrap_or_else(|| activity_kind_title(locale, &item));
        let body = if item.preview.trim().is_empty() {
            tr(
                locale,
                "activity.noPreview",
                "Prévia da mensagem indisponível",
            )
            .to_string()
        } else {
            item.preview.clone()
        };
        let time = activity_time(item.timestamp_ms);
        let open_action = item
            .source_message_id
            .clone()
            .filter(|message_id| !message_id.is_empty())
            .map(|message_id| {
                let chat_id = item.source_thread_id.clone();
                let chat_title = item.thread_topic.clone();
                div()
                    .id("activity-open-conversation")
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(5.))
                    .bg(rgb(theme.brand))
                    .text_size(px(12.))
                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.88))
                    .child(tr(locale, "activity.openConversation", "Abrir conversa"))
                    .on_click(cx.listener(move |this, _, _, _| {
                        this.emit(ActivityFeedIntent::OpenMessage {
                            chat_id: chat_id.clone(),
                            message_id: message_id.clone(),
                            chat_title: chat_title.clone(),
                        });
                    }))
                    .into_any_element()
            });
        let can_open = !item.source_thread_id.trim().is_empty();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .size_full()
            .bg(rgb(theme.background))
            .when(round_bottom_right, |root| {
                root.rounded_br(px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h(px(64.))
                    .px(px(24.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(3.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(format!("{caption} · {time}")),
                    ),
            )
            .child(
                div()
                    .id("activity-message-content")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(28.))
                    .py(px(24.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .mb(px(12.))
                            .child(avatar(&actor, theme, 34.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(theme.text))
                                            .child(actor.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(theme.muted))
                                            .child(time),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(820.))
                            .ml(px(44.))
                            .px(px(16.))
                            .py(px(13.))
                            .rounded(px(8.))
                            .bg(rgb(theme.surface))
                            .text_size(px(14.))
                            .text_color(rgb(theme.text))
                            .line_height(px(21.))
                            .child(body),
                    )
                    .when(can_open, |panel| {
                        panel.child(div().flex().ml(px(44.)).mt(px(18.)).children(open_action))
                    }),
            )
            .into_any_element()
    }
}

impl Render for ActivityFeedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.activity");
        let theme = self.theme;
        let locale = self.locale;
        let visible_count = self.visible_items().len();
        let activity_list_state = self.list_state.clone();
        let weak_activity_feed = cx.entity().downgrade();
        let rows = gpui::list(activity_list_state, move |index, _window, app| {
            weak_activity_feed
                .update(app, |view, cx| {
                    let Some(item) = view.visible_items().get(index).cloned().cloned() else {
                        return div().into_any_element();
                    };
                    let selected =
                        view.selected_message_id.as_deref() == Some(item.message_id.as_str());
                    view.render_item_row(item, selected, cx)
                })
                .unwrap_or_else(|_| div().into_any_element())
        })
        .size_full();
        let list_content = if self.snapshot.items.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .flex_1()
                .gap(px(8.))
                .px(px(24.))
                .text_center()
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(tr(locale, "activity.emptyTitle", "Você está em dia")),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "activity.emptyBody",
                            "Quando houver uma nova atividade, ela aparecerá aqui.",
                        )),
                )
                .into_any_element()
        } else if visible_count == 0 {
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .px(px(22.))
                .text_size(px(12.))
                .text_color(rgb(theme.muted))
                .text_center()
                .child(tr(
                    locale,
                    "activity.noFilterResults",
                    "Nenhuma atividade corresponde aos filtros.",
                ))
                .into_any_element()
        } else {
            rows.into_any_element()
        };
        let selected_item = self
            .snapshot
            .items
            .iter()
            .find(|item| self.selected_message_id.as_deref() == Some(item.message_id.as_str()))
            .cloned();
        let unread_count = self
            .snapshot
            .items
            .iter()
            .filter(|item| !self.snapshot.is_read(item))
            .count();
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let detail = self.render_detail(selected_item, bottom_right_corner, cx);

        div()
            .id("activity-feed-page")
            .flex()
            .size_full()
            .bg(rgb(theme.background))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .text_color(rgb(theme.text))
            .child(
                div()
                    .id("activity-feed-list")
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(420.))
                    .max_w(px(460.))
                    .min_w(px(330.))
                    .h_full()
                    .border_r_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.background))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(60.))
                            .px(px(20.))
                            .border_b_1()
                            .border_color(rgb(theme.line))
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(tr(locale, "activity.title", "Atividade")),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(10.))
                                    .bg(rgb(theme.surface2))
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(format!("{unread_count}")),
                            ),
                    )
                    .child(self.render_filters(cx))
                    .child(
                        div()
                            .id("activity-feed-items")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.))
                            .child(list_content),
                    ),
            )
            .child(detail)
    }
}

fn avatar(name: &str, theme: Theme, size: f32) -> impl IntoElement {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(theme.brand))
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme.color_rgb("textOnAccent")))
        .child(initials(name))
}

fn initials(name: &str) -> String {
    let initials = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    if initials.is_empty() {
        "?".to_owned()
    } else {
        initials
    }
}

fn activity_actor(item: &ActivityBadgeItem) -> String {
    if item.source_user_name.trim().is_empty() {
        "Microsoft Teams".to_owned()
    } else {
        item.source_user_name.clone()
    }
}

fn activity_caption(locale: Locale, item: &ActivityBadgeItem) -> SharedString {
    let actor = activity_actor(item);
    let activity_type = item.activity_type.to_ascii_lowercase();
    let (key, fallback) = if activity_type.contains("mention") {
        ("activity.action.mention", "{name} mencionou você")
    } else if activity_type.contains("reply") || activity_type.contains("message") {
        ("activity.action.reply", "{name} respondeu à sua mensagem")
    } else if activity_type.contains("reaction") {
        ("activity.action.reaction", "{name} reagiu à sua mensagem")
    } else {
        ("activity.action.generic", "{name} enviou uma atividade")
    };
    tr_args(locale, key, fallback, [("name", actor.as_str())])
}

fn activity_kind_title(locale: Locale, item: &ActivityBadgeItem) -> SharedString {
    let activity_type = item.activity_type.to_ascii_lowercase();
    if activity_type.contains("mention") {
        tr(locale, "activity.kind.mention", "Menção")
    } else if activity_type.contains("reply") || activity_type.contains("message") {
        tr(locale, "activity.kind.reply", "Resposta")
    } else if activity_type.contains("reaction") {
        tr(locale, "activity.kind.reaction", "Reação")
    } else {
        tr(locale, "activity.kind.generic", "Atividade")
    }
}

fn is_mention(item: &ActivityBadgeItem) -> bool {
    item.activity_type.to_ascii_lowercase().contains("mention")
}

fn is_brand_mention(item: &ActivityBadgeItem) -> bool {
    is_mention(item)
        && matches!(
            item.activity_subtype.to_ascii_lowercase().as_str(),
            "tag" | "channel" | "team"
        )
}

fn activity_time(timestamp_ms: i64) -> String {
    let Some(time) = DateTime::<Utc>::from_timestamp_millis(timestamp_ms) else {
        return String::new();
    };
    let local = time.with_timezone(&Local);
    if local.date_naive() == Local::now().date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%d/%m").to_string()
    }
}
