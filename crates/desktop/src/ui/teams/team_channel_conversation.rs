use crate::ui::{
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{Context, Entity, Render, SharedString, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

use super::team_text_field::TeamTextField;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamConversationIntent {
    Published {
        team: String,
        channel: String,
        body: String,
    },
    OpenPostMenu(String),
    React(String),
    OpenThread(String),
    Share(String),
}

type IntentHandler = Rc<dyn Fn(TeamConversationIntent)>;

#[derive(Clone, Debug)]
pub struct TeamPost {
    pub post_id: String,
    pub team_id: String,
    pub channel_id: String,
    pub team_name: String,
    pub channel_name: String,
    pub subject: String,
    pub author: String,
    pub initials: String,
    pub tint: u32,
    pub time: String,
    pub body: String,
    pub reactions: String,
    pub replies: String,
    pub thread: Vec<TeamPostReply>,
    pub important: bool,
}

#[derive(Clone, Debug)]
pub struct TeamPostReply {
    pub reply_id: String,
    pub author: String,
    pub initials: String,
    pub time: String,
    pub body: String,
    pub reaction: String,
}
impl TeamPost {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        team: impl Into<String>,
        channel: impl Into<String>,
        author: impl Into<String>,
        initials: impl Into<String>,
        tint: u32,
        time: impl Into<String>,
        body: impl Into<String>,
        reactions: impl Into<String>,
        replies: impl Into<String>,
    ) -> Self {
        Self {
            post_id: id.into(),
            team_id: String::new(),
            channel_id: String::new(),
            team_name: team.into(),
            channel_name: channel.into(),
            subject: String::new(),
            author: author.into(),
            initials: initials.into(),
            tint,
            time: time.into(),
            body: body.into(),
            reactions: reactions.into(),
            replies: replies.into(),
            thread: Vec::new(),
            important: false,
        }
    }

    pub fn with_thread(mut self, thread: Vec<TeamPostReply>) -> Self {
        self.thread = thread;
        self
    }
}

pub struct TeamChannelConversation {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub channel_name: String,
    pub read_only: bool,
    pub posts: Vec<TeamPost>,
    pub draft: String,
    pub last_intent: Option<TeamConversationIntent>,
    action_handler: Option<IntentHandler>,
    composer_input: Option<Entity<TeamTextField>>,
}
impl TeamChannelConversation {
    pub fn new(
        theme: Theme,
        locale: Locale,
        team: impl Into<String>,
        channel: impl Into<String>,
    ) -> Self {
        Self {
            theme,
            locale,
            team_name: team.into(),
            channel_name: channel.into(),
            read_only: false,
            posts: Vec::new(),
            draft: String::new(),
            last_intent: None,
            action_handler: None,
            composer_input: None,
        }
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(TeamConversationIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }
    pub fn set_posts(&mut self, posts: Vec<TeamPost>, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.teams.team_channel_conversation.set_posts");
        self.posts = posts;
        cx.notify();
    }
    fn emit(&mut self, intent: TeamConversationIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.action_handler {
            handler(intent);
        }
    }
    fn publish(&mut self, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let body = self.draft.trim().to_owned();
        if body.is_empty() {
            return;
        }
        self.emit(TeamConversationIntent::Published {
            team: self.team_name.clone(),
            channel: self.channel_name.clone(),
            body: body.clone(),
        });
        self.draft.clear();
        cx.notify();
    }
}

pub(super) fn post_card(
    theme: Theme,
    locale: Locale,
    post: &TeamPost,
    read_only: bool,
    inline_reply: Option<Entity<TeamTextField>>,
    reply_enabled: bool,
    on_react: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_menu: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_thread: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_submit_reply: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_share: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let menu = div()
        .id(SharedString::from(format!("post-menu-{}", post.post_id)))
        .text_size(px(14.))
        .text_color(rgb(theme.muted))
        .cursor_pointer()
        .child("⋯")
        .tooltip(move |_, cx| {
            cx.new(|_| {
                StyledToolTip::new(
                    theme,
                    tr(
                        locale,
                        "chat-screen-labels.conversationActions",
                        "Ações da conversa",
                    ),
                )
            })
            .into()
        })
        .when(!read_only, |menu| menu.on_click(on_menu))
        .when(read_only, |menu| menu.w(px(0.)).h(px(0.)).opacity(0.));
    let reaction_button = div()
        .id(SharedString::from(format!(
            "post-reaction-{}",
            post.post_id
        )))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(12.))
        .bg(rgb(theme.surface2))
        .text_size(px(9.))
        .child(if post.reactions.is_empty() {
            tr(locale, "reaction.reactions.0", "♡  Curtir")
        } else {
            gpui::SharedString::from(post.reactions.clone())
        })
        .when(!read_only, |button| {
            button.cursor_pointer().on_click(on_react)
        });
    let reply_label = post.replies.clone();
    let inline_reply_row = inline_reply.map(|input| {
        div()
            .flex()
            .items_center()
            .gap(px(7.))
            .pt(px(5.))
            .child(div().flex_1().min_w(px(0.)).child(input.into_any_element()))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "post-inline-reply-send-{}",
                        post.post_id
                    )))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .text_size(px(9.))
                    .text_color(rgb(if reply_enabled {
                        theme.text
                    } else {
                        theme.muted
                    }))
                    .bg(rgb(theme.surface2))
                    .when(reply_enabled, |button| button.cursor_pointer())
                    .on_click(on_submit_reply)
                    .child(tr(locale, "common.send", "Enviar")),
            )
    });
    let card = div()
        .flex()
        .flex_col()
        .gap(px(9.))
        .p(px(12.))
        .rounded(px(8.))
        .bg(theme.color("surface1"))
        .border_1()
        .border_color(rgb(if post.important {
            theme.brand_bright
        } else {
            theme.line
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .child(
                    div()
                        .size(px(32.))
                        .rounded_full()
                        .bg(rgb(theme.color_rgb("channelAvatarDefault")))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(9.))
                        .text_color(rgb(theme.color_rgb("textOnAccent")))
                        .child(post.initials.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(post.author.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(8.))
                                .text_color(rgb(theme.muted))
                                .child(post.time.clone()),
                        ),
                )
                .child(menu),
        )
        .when(!post.subject.is_empty(), |card| {
            card.child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(post.subject.clone()),
            )
        })
        .child(div().text_size(px(10.)).child(post.body.clone()))
        .when(!post.thread.is_empty(), |card| {
            card.child(div().flex().flex_col().gap(px(5.)).pt(px(4.)).children(
                post.thread.iter().map(|reply| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(rgb(theme.surface2))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(reply.author.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(8.))
                                        .text_color(rgb(theme.muted))
                                        .child(reply.time.clone()),
                                ),
                        )
                        .child(div().text_size(px(9.)).child(reply.body.clone()))
                }),
            ))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .pt(px(3.))
                .child(reaction_button)
                .child(
                    div()
                        .id(SharedString::from(format!("post-thread-{}", post.post_id)))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(12.))
                        .text_size(px(9.))
                        .text_color(rgb(theme.muted))
                        .hover(|s| s.bg(rgb(theme.surface2)))
                        .child(reply_label)
                        .cursor_pointer()
                        .on_click(on_thread),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id(SharedString::from(format!("post-share-{}", post.post_id)))
                        .px(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child("↗")
                        .cursor_pointer()
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    theme,
                                    tr(locale, "message-actions.copyLink", "Copiar link"),
                                )
                            })
                            .into()
                        })
                        .on_click(on_share),
                ),
        );
    if let Some(reply_row) = inline_reply_row {
        card.child(reply_row)
    } else {
        card
    }
}

impl Render for TeamChannelConversation {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.channel_conversation");
        let weak_self = cx.entity().downgrade();
        let t = self.theme;
        let l = self.locale;
        if self.composer_input.is_none() {
            let change_weak = weak_self.clone();
            let submit_weak = weak_self.clone();
            let initial = self.draft.clone();
            let initial_enabled = !self.read_only;
            self.composer_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-conversation.write",
                    "Escrever no canal {channel}",
                    initial,
                    None,
                    36.,
                    rgb(t.background),
                    t.line,
                    initial_enabled,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                this.draft = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-post-composer-input")
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        let _ = view.update(app, |this, cx| this.publish(cx));
                    }
                })
            }));
        }
        let composer_input = self.composer_input.as_ref().unwrap().clone();
        let draft = self.draft.clone();
        let read_only = self.read_only;
        let placeholder = if read_only {
            tr(
                l,
                "channel-conversation.archivedReadOnly",
                "As mensagens estão disponíveis somente para leitura.",
            )
            .to_string()
        } else {
            tr(
                l,
                "channel-conversation.write",
                "Escrever no canal {channel}",
            )
            .to_string()
            .replace("{channel}", &self.channel_name)
        };
        composer_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.background), t.line, field_cx);
            field.set_text(draft, field_cx);
            field.configure(!read_only, None, Some(placeholder), field_cx);
        });
        let can_send = !self.read_only && !self.draft.trim().is_empty();
        // The Qt component shows the empty hint only when its source model is
        // empty. A non-empty model containing posts for other channels leaves
        // this filtered list blank without the hint, so preserve that behavior.
        let has_posts = !self.posts.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_full()
                            .bg(rgb(t.color_rgb("teamAvatarAccent")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .child("NB"),
                    )
                    .child(div().flex_1().child(composer_input.clone()))
                    .child(
                        div()
                            .id("team-post-send")
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .bg(rgb(if can_send { t.brand } else { t.muted2 }))
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .text_size(px(14.))
                            .child("➤")
                            .when(can_send, |button| button.cursor_pointer())
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        t,
                                        tr(l, "channel-conversation.send", "Enviar mensagem"),
                                    )
                                })
                                .into()
                            })
                            .when(can_send, |button| {
                                button.on_click(cx.listener(|this, _, _, cx| this.publish(cx)))
                            }),
                    ),
            )
            .child(
                div()
                    .id("channel-posts")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(10.))
                    .overflow_y_scroll()
                    .children(
                        self.posts
                            .iter()
                            .filter(|p| {
                                p.team_name == self.team_name && p.channel_name == self.channel_name
                            })
                            .map(|p| {
                                let post_id = p.post_id.clone();
                                let react_id = post_id.clone();
                                let menu_id = post_id.clone();
                                let thread_id = post_id.clone();
                                let share_id = post_id.clone();
                                post_card(
                                    t,
                                    l,
                                    p,
                                    self.read_only,
                                    None,
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(post) = this
                                            .posts
                                            .iter_mut()
                                            .find(|post| post.post_id == react_id)
                                        {
                                            post.reactions = if post.reactions.is_empty() {
                                                "👍 1".into()
                                            } else {
                                                String::new()
                                            };
                                        }
                                        this.emit(TeamConversationIntent::React(react_id.clone()));
                                        cx.notify();
                                    }),
                                    cx.listener(move |this, _, _, cx| {
                                        this.emit(TeamConversationIntent::OpenPostMenu(
                                            menu_id.clone(),
                                        ));
                                        cx.notify();
                                    }),
                                    cx.listener(move |this, _, _, cx| {
                                        this.emit(TeamConversationIntent::OpenThread(
                                            thread_id.clone(),
                                        ));
                                        cx.notify();
                                    }),
                                    |_, _, _| {},
                                    cx.listener(move |this, _, _, cx| {
                                        this.emit(TeamConversationIntent::Share(share_id.clone()));
                                        cx.notify();
                                    }),
                                )
                            }),
                    ),
            )
            .when(!has_posts, |element| {
                element.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child(tr(
                            l,
                            "channel-conversation.empty",
                            "Este canal ainda não tem mensagens.",
                        )),
                )
            })
    }
}
