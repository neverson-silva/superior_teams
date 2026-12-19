use super::message_attachment_preview_dialog::MessageAttachmentPreviewDialog;
use super::{
    ChatMessage, MessageAttachmentPreviewRequest, ProtectedMessageImageRequest, message_composer,
};
use crate::ui::{
    i18n::{Locale, tr, tr_args},
    teams::TeamTextArea,
    theme::{Theme, chat_layout},
    windowing::{
        MEETING_TITLEBAR_HEIGHT_POINTS, WindowResizeHandlesView, client_window_controls,
        uses_client_titlebar,
    },
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, Pixels, Point, Render,
    ScrollHandle, SharedString, Window, div, prelude::*, px, rgb,
};
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Debug, Default)]
pub struct DetachedSharedFile {
    pub file_name: String,
    pub sender: String,
    pub date: String,
    pub category: String,
}

#[derive(Clone, Debug, Default)]
pub struct DetachedChatApp {
    pub app_name: String,
    pub app_type: String,
}

#[derive(Clone, Debug)]
pub enum ChatConversationWindowIntent {
    MessageAdded(ChatMessage),
    OpenExternalUrl {
        url: String,
    },
    OpenAttachmentPreview {
        request: MessageAttachmentPreviewRequest,
    },
    LoadMessageImage {
        request: ProtectedMessageImageRequest,
        retry: bool,
    },
    AttachmentDownload {
        name: String,
        path: String,
    },
    OpenProfile {
        user_id: String,
        display_name: String,
    },
}

type IntentHandler = Rc<dyn Fn(ChatConversationWindowIntent, &mut Context<ChatConversationWindow>)>;

/// Detached conversation window. The parent supplies its timeline and routes
/// conversation operations through the typed handler.
pub struct ChatConversationWindow {
    pub theme: Theme,
    pub locale: Locale,
    pub chat_id: String,
    pub chat_title: String,
    pub initials: String,
    pub tint: u32,
    pub group: bool,
    pub typing_preview: String,
    pub messages: Vec<ChatMessage>,
    pub message_media_json: String,
    message_media: Arc<serde_json::Value>,
    message_image_cache: Option<Entity<super::lru_image_cache::BoundedLruImageCache>>,
    pub shared_files: Vec<DetachedSharedFile>,
    pub apps: Vec<DetachedChatApp>,
    pub selected_tab: String,
    pub draft: String,
    pub important_draft: bool,
    pub formatting_open: bool,
    pub add_site_open: bool,
    pub site_name: String,
    pub site_url: String,
    pub pending_remove_site: Option<String>,
    pub conversation_issue: String,
    pub emoji_open: bool,
    emoji_skin_tone: crate::domain::appearance_settings::EmojiSkinTone,
    message_scroll_handle: ScrollHandle,
    on_intent: Option<IntentHandler>,
    preview_dialog: Option<Entity<MessageAttachmentPreviewDialog>>,
    composer_input: Option<Entity<TeamTextArea>>,
    site_name_focus: Option<FocusHandle>,
    site_url_focus: Option<FocusHandle>,
    titlebar_press_position: Option<Point<Pixels>>,
}

impl ChatConversationWindow {
    pub fn new(
        theme: Theme,
        locale: Locale,
        id: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            theme,
            locale,
            chat_id: id.into(),
            chat_title: title.into(),
            initials: "ST".into(),
            tint: Theme::dark().avatar_palette_color(0),
            group: true,
            typing_preview: String::new(),
            messages: Vec::new(),
            message_media_json: "{}".into(),
            message_media: Arc::new(serde_json::Value::Null),
            message_image_cache: None,
            shared_files: Vec::new(),
            apps: Vec::new(),
            selected_tab: "chat".into(),
            draft: String::new(),
            important_draft: false,
            formatting_open: false,
            add_site_open: false,
            site_name: String::new(),
            site_url: String::new(),
            pending_remove_site: None,
            conversation_issue: String::new(),
            emoji_open: false,
            emoji_skin_tone: crate::domain::appearance_settings::EmojiSkinTone::Default,
            message_scroll_handle: ScrollHandle::new(),
            on_intent: None,
            preview_dialog: None,
            composer_input: None,
            site_name_focus: None,
            site_url_focus: None,
            titlebar_press_position: None,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        id: impl Into<String>,
        title: impl Into<String>,
        on_intent: impl Fn(ChatConversationWindowIntent, &mut Context<Self>) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale, id, title);
        view.on_intent = Some(Rc::new(on_intent));
        view
    }

    pub fn set_action_handler(
        &mut self,
        on_intent: impl Fn(ChatConversationWindowIntent, &mut Context<Self>) + 'static,
    ) {
        self.on_intent = Some(Rc::new(on_intent));
    }

    pub fn set_preview_dialog(&mut self, dialog: Entity<MessageAttachmentPreviewDialog>) {
        self.preview_dialog = Some(dialog);
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        self.theme = theme;
        self.locale = locale;
        if let Some(dialog) = &self.preview_dialog {
            dialog.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                cx.notify();
            });
        }
    }

    pub fn set_emoji_skin_tone(
        &mut self,
        tone: crate::domain::appearance_settings::EmojiSkinTone,
        cx: &mut Context<Self>,
    ) {
        self.emoji_skin_tone = tone;
        cx.notify();
    }

    pub fn set_chat_identity(
        &mut self,
        title: impl Into<String>,
        initials: impl Into<String>,
        tint: u32,
        group: bool,
    ) {
        self.chat_title = title.into();
        self.initials = initials.into();
        self.tint = tint;
        self.group = group;
    }

    pub fn set_messages(&mut self, messages: Vec<ChatMessage>) {
        self.messages = messages;
    }

    pub fn set_typing_preview(&mut self, typing_preview: String, cx: &mut Context<Self>) -> bool {
        if self.typing_preview == typing_preview {
            return false;
        }
        self.typing_preview = typing_preview;
        cx.notify();
        true
    }

    pub fn set_message_media_json(&mut self, message_media_json: String, cx: &mut Context<Self>) {
        if self.message_media_json != message_media_json {
            let parsed = serde_json::from_str::<serde_json::Value>(&message_media_json)
                .unwrap_or(serde_json::Value::Null);
            self.message_media = Arc::new(parsed);
            self.message_media_json = message_media_json;
            let media_json = self.message_media_json.clone();
            if let Some(dialog) = &self.preview_dialog {
                dialog.update(cx, move |view, cx| {
                    view.set_message_media_json(&media_json, cx);
                });
            }
            cx.notify();
        }
    }

    pub fn replace_messages(&mut self, messages: Vec<ChatMessage>, cx: &mut Context<Self>) {
        self.set_messages(messages);
        cx.notify();
    }

    pub fn append_messages(&mut self, incoming: Vec<ChatMessage>, cx: &mut Context<Self>) {
        let mut changed = false;
        for message in incoming {
            if let Some(existing) = self
                .messages
                .iter_mut()
                .find(|existing| existing.id == message.id)
            {
                *existing = message;
                changed = true;
            } else {
                self.messages.push(message);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn set_conversation_issue(&mut self, issue: impl Into<String>, cx: &mut Context<Self>) {
        self.conversation_issue = issue.into();
        cx.notify();
    }

    pub fn set_shared_files(&mut self, files: Vec<DetachedSharedFile>) {
        self.shared_files = files;
    }

    pub fn set_apps(&mut self, apps: Vec<DetachedChatApp>) {
        self.apps = apps;
    }

    pub fn set_initial_content(
        &mut self,
        messages: Vec<ChatMessage>,
        shared_files: Vec<DetachedSharedFile>,
        apps: Vec<DetachedChatApp>,
    ) {
        self.messages = messages;
        self.shared_files = shared_files;
        self.apps = apps;
    }

    fn emit(&self, intent: ChatConversationWindowIntent, cx: &mut Context<Self>) {
        if let Some(handler) = &self.on_intent {
            handler(intent, cx);
        }
    }

    fn send_message(&mut self, cx: &mut Context<Self>) {
        let body = self.draft.trim().to_owned();
        if body.is_empty() {
            return;
        }
        let message = ChatMessage {
            id: format!("detached-{}", uuid::Uuid::new_v4()),
            created_at: chrono::Utc::now().to_rfc3339(),
            sender_id: String::new(),
            author: tr(self.locale, "chat-preview.you", "Você").to_string(),
            initials: String::new(),
            tint: Theme::dark().avatar_palette_color(0),
            time: chrono::Local::now().format("%H:%M").to_string(),
            date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            body,
            content_json: String::new(),
            mine: true,
            important: self.important_draft,
            urgent: false,
            reaction: None,
            reactions: Vec::new(),
            has_attachment: false,
            delivery_state: "sent".into(),
            read_receipt_state: String::new(),
            edited: false,
        };
        self.messages.push(message.clone());
        self.message_scroll_handle
            .scroll_to_item(self.messages.len().saturating_sub(1));
        self.emit(ChatConversationWindowIntent::MessageAdded(message), cx);
        self.draft.clear();
        self.important_draft = false;
        self.emoji_open = false;
        cx.notify();
    }

    fn edit_site_name(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        edit_text(&mut self.site_name, event, 50);
        cx.notify();
    }

    fn edit_site_url(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        edit_text(&mut self.site_url, event, 2048);
        cx.notify();
    }

    fn navigate_to_quoted_message(&mut self, message_id: String, cx: &mut Context<Self>) {
        if let Some(index) = self
            .messages
            .iter()
            .position(|message| message.id == message_id)
        {
            self.message_scroll_handle.scroll_to_item(index);
            self.conversation_issue.clear();
        } else {
            self.conversation_issue = tr(
                self.locale,
                "chat-conversation.quoteUnavailable",
                "A mensagem citada não está disponível nesta janela.",
            )
            .to_string();
        }
        cx.notify();
    }

    fn wrap_draft(&mut self, before: &str, after: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.composer_input.clone() {
            input.update(cx, |field, field_cx| {
                let selection = field.selected_range();
                let text = field.text.clone();
                let value = if selection.start < selection.end {
                    text[selection.clone()].to_owned()
                } else {
                    "texto".to_owned()
                };
                let replacement = format!("{before}{value}{after}");
                let inner_start = selection.start + before.len();
                field.replace_range(selection, &replacement, field_cx);
                field.select_range(inner_start, inner_start + value.len(), field_cx);
            });
        }
        cx.notify();
    }

    fn insert_draft_at_selection(&mut self, insertion: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.composer_input.clone() {
            input.update(cx, |field, field_cx| {
                let selection = field.selected_range();
                field.replace_range(selection, insertion, field_cx);
            });
        } else {
            self.draft.push_str(insertion);
        }
        cx.notify();
    }

    fn add_site(&mut self, cx: &mut Context<Self>) {
        let name = self.site_name.trim();
        let url = self.site_url.trim();
        if name.is_empty() || !(url.starts_with("https://") || url.starts_with("http://")) {
            return;
        }
        self.apps.push(DetachedChatApp {
            app_name: name.chars().take(50).collect(),
            app_type: "Website".into(),
        });
        self.site_name.clear();
        self.site_url.clear();
        self.add_site_open = false;
        cx.notify();
    }
}

fn edit_text(value: &mut String, event: &KeyDownEvent, limit: usize) {
    if event.keystroke.key == "backspace" {
        value.pop();
    } else if !event.keystroke.modifiers.control
        && !event.keystroke.modifiers.platform
        && let Some(character) = event.keystroke.key_char.as_ref()
        && value.chars().count() < limit
    {
        value.push_str(character);
    }
}

impl Render for ChatConversationWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.conversation_window");
        if self.site_name_focus.is_none() {
            self.site_name_focus = Some(cx.focus_handle());
            self.site_url_focus = Some(cx.focus_handle());
        }
        let t = self.theme;
        let l = self.locale;
        let message_scroll_handle = self.message_scroll_handle.clone();
        let window_width = window.bounds().size.width / px(1.);
        let rail_inset = crate::ui::theme::chat_layout::rail_inset(window_width);
        let message_list_width = (window_width - rail_inset * 2.).max(0.);
        let bubble_max_width = (message_list_width * 0.84).min(800.);
        let site_name_focus = self
            .site_name_focus
            .clone()
            .expect("detached site name focus initialized");
        let site_url_focus = self
            .site_url_focus
            .clone()
            .expect("detached site URL focus initialized");

        let tabs = [
            ("chat", tr(l, "chat-list.chat", "Chat")),
            ("shared", tr(l, "chat-list.shared", "Compartilhado")),
        ]
        .into_iter()
        .map(|(key, label)| {
            let active = self.selected_tab == key;
            div()
                .id(SharedString::from(format!("detached-chat-tab-{key}")))
                .h_full()
                .px(px(9.))
                .flex()
                .items_center()
                .border_b_2()
                .border_color(rgb(if active { t.brand_bright } else { t.surface }))
                .text_color(rgb(if active { t.text } else { t.muted }))
                .text_size(px(12.))
                .child(label)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_tab = key.into();
                    this.conversation_issue.clear();
                    cx.notify();
                }))
                .into_any_element()
        })
        .collect::<Vec<_>>();

        let detached_image_cache = self
            .message_image_cache
            .get_or_insert_with(|| super::lru_image_cache::BoundedLruImageCache::new(48, cx))
            .clone();
        let chat_id = self.chat_id.clone();
        let message_media = self.message_media.clone();
        let last_outgoing_id = self
            .messages
            .iter()
            .rev()
            .find(|message| {
                message.mine && !matches!(message.delivery_state.as_str(), "system" | "deleted")
            })
            .map(|message| message.id.clone());
        let messages = self
            .messages
            .iter()
            .map(|message| {
                let own = message.mine;
                let bubble_min_width = if message.has_attachment {
                    230.0f32.min(bubble_max_width)
                } else {
                    0.0
                };
                let mut body_view = super::message_content_view::MessageContentView {
                    theme: t,
                    locale: l,
                    body: message.body.clone(),
                    message_id: message.id.clone(),
                    current_user_id: String::new(),
                    selection_width: (bubble_max_width - 30.).max(1.),
                    content_json: message.content_json.clone(),
                    outgoing: own,
                    attachment_names: if message.has_attachment {
                        vec![message.body.clone()]
                    } else {
                        Vec::new()
                    },
                    quote: None,
                    edited: false,
                    format_bold_markdown: message.has_application_sender(),
                    card_input_values: Default::default(),
                    card_input_fields: Default::default(),
                    card_busy: Default::default(),
                    card_action_notes: Default::default(),
                    card_local_state: Default::default(),
                    card_choice_results: Default::default(),
                    card_choice_queries: Default::default(),
                };
                let layout = body_view.layout_metrics(window, cx, 0);
                body_view.selection_width = layout
                    .read(cx)
                    .metrics
                    .max_content_width
                    .min((bubble_max_width - 30.).max(1.))
                    .max(1.);
                let rich_content_surface =
                    message.has_application_sender() || body_view.has_rich_card_content();
                let content = body_view
                    .render_with_parsed_media_in_cache(
                        cx,
                        &chat_id,
                        &message_media,
                        Some(detached_image_cache.clone()),
                        |this, url, cx| {
                            this.emit(ChatConversationWindowIntent::OpenExternalUrl { url }, cx);
                            cx.notify();
                        },
                        |this, user_id, display_name, cx| {
                            this.emit(
                                ChatConversationWindowIntent::OpenProfile {
                                    user_id,
                                    display_name,
                                },
                                cx,
                            );
                            cx.notify();
                        },
                        |this, message_id, cx| {
                            this.navigate_to_quoted_message(message_id, cx);
                        },
                        |_, _, _| {},
                        |this, request, cx| {
                            if let Some(dialog) = &this.preview_dialog {
                                dialog.update(cx, |view, cx| view.open(request.clone(), cx));
                            } else {
                                this.emit(
                                    ChatConversationWindowIntent::OpenAttachmentPreview { request },
                                    cx,
                                );
                            }
                            cx.notify();
                        },
                        |this, request, cx| {
                            this.emit(
                                ChatConversationWindowIntent::LoadMessageImage {
                                    request,
                                    retry: true,
                                },
                                cx,
                            );
                            cx.notify();
                        },
                    )
                    .into_any_element();
                let sender_avatar = div()
                    .size(px(30.))
                    .rounded_full()
                    .bg(rgb(message.tint))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(9.))
                    .text_color(rgb(t.color_rgb("textOnAccent")))
                    .child(message.initials.clone());
                let sender_line = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(t.color_rgb("chatMessageSender")))
                            .child(message.author.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(t.muted))
                            .child(message.time.clone()),
                    );
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .max_w(px(bubble_max_width))
                    .when(own, |element| element.items_end())
                    .when(!own, |element| {
                        element.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .pb(px(3.))
                                .child(sender_avatar)
                                .child(sender_line),
                        )
                    })
                    .child(
                        div()
                            .min_w(px(bubble_min_width))
                            .max_w(px(bubble_max_width))
                            .px(px(15.))
                            .py(px(9.))
                            .rounded(px(6.))
                            .bg(rgb(
                                t.message_bubble_background_rgb(own, rich_content_surface)
                            ))
                            .text_size(px(14.))
                            .child(content),
                    )
                    .when(message.important, |element| {
                        element.child(div().text_size(px(9.)).text_color(rgb(t.warning)).child(tr(
                            l,
                            "message-important.label",
                            "Importante",
                        )))
                    })
                    .when(
                        message
                            .reaction
                            .as_deref()
                            .is_some_and(|reaction| !reaction.is_empty()),
                        |element| {
                            element.child(
                                div()
                                    .px(px(7.))
                                    .py(px(2.))
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(message.reaction.clone().unwrap_or_default()),
                            )
                        },
                    )
                    .child(super::message_delivery_status::render(
                        t,
                        l,
                        &message.delivery_state,
                        &message.read_receipt_state,
                        own,
                        own && last_outgoing_id.as_deref() == Some(message.id.as_str()),
                    ))
            })
            .collect::<Vec<_>>();
        let chat_body = div()
            .image_cache(detached_image_cache)
            .id("detached-chat-messages")
            .flex()
            .flex_col_reverse()
            .flex_1()
            .gap(px(11.))
            .px(px(rail_inset))
            .pt(px(20.))
            .pb(px(8.))
            .track_scroll(&message_scroll_handle)
            .overflow_y_scroll()
            .children(messages);
        let shared_rows = self.shared_files.iter().map(|file| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(54.))
                .px(px(10.))
                .rounded(px(6.))
                .hover(|style| style.bg(rgb(t.surface2)))
                .child(
                    div()
                        .text_size(px(17.))
                        .text_color(rgb(t.brand_bright))
                        .child(if file.category == "Imagem" {
                            "▧"
                        } else {
                            "▤"
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(t.text))
                                .child(file.file_name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(rgb(t.muted))
                                .child(format!(
                                    "{} · {} · {}",
                                    file.sender, file.date, file.category
                                )),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "detached-shared-file-open-{}",
                            file.file_name
                        )))
                        .px(px(6.))
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child("↗")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.conversation_issue = tr(
                                this.locale,
                                "chat-conversation.externalFileOpenUnavailable",
                                "A abertura de arquivos externos está desativada nesta versão simulada.",
                            )
                            .to_string();
                            cx.notify();
                        })),
                )
        });
        let shared_body = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(3.))
            .p(px(16.))
            .child(
                div()
                    .pb(px(5.))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(
                        l,
                        "shared-files.label",
                        "Arquivos compartilhados nesta conversa",
                    )),
            )
            .children(shared_rows);

        let apps = self.apps.iter().enumerate().map(|(index, app)| {
            let app_name = app.app_name.clone();
            let pending_remove = self.pending_remove_site.as_deref() == Some(app.app_name.as_str());
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .w(px(360.))
                .h(px(66.))
                .px(px(11.))
                .rounded(px(8.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.line))
                .child(
                    div()
                        .text_size(px(19.))
                        .text_color(rgb(t.brand_bright))
                        .child("▧"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(app.app_name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(rgb(t.muted))
                                .child(app.app_type.clone()),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("detached-app-open-{index}")))
                        .px(px(6.))
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child("↗")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.conversation_issue = tr(
                                this.locale,
                                "channel-tabs.externalDisabled",
                                "A abertura de sites externos está desativada nesta demonstração local.",
                            )
                            .to_string();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("detached-app-remove-{index}")))
                        .px(px(6.))
                        .text_size(px(13.))
                        .text_color(rgb(if pending_remove {
                            t.brand_bright
                        } else {
                            t.muted
                        }))
                        .child(if pending_remove { "✓" } else { "×" })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.pending_remove_site.as_deref() == Some(app_name.as_str()) {
                                if index < this.apps.len() {
                                    this.apps.remove(index);
                                }
                                this.pending_remove_site = None;
                            } else {
                                this.pending_remove_site = Some(app_name.clone());
                            }
                            cx.notify();
                        })),
                )
        });
        let apps_body = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(9.))
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .pb(px(2.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr(l, "chat-tabs.section", "Apps e guias da conversa")),
                    )
                    .child(
                        div()
                            .id("detached-app-add-toggle")
                            .px(px(7.))
                            .py(px(5.))
                            .text_size(px(12.))
                            .text_color(rgb(t.brand_bright))
                            .child("＋")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_site_open = !this.add_site_open;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.pending_remove_site.is_some(), |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(t.warning))
                        .child(tr_args(
                            l,
                            "chat-tabs.confirmUnpinFor",
                            "Confirme a desafixação de {name}",
                            [(
                                "name",
                                self.pending_remove_site.as_deref().unwrap_or_default(),
                            )],
                        )),
                )
            })
            .when(self.add_site_open, |element| {
                element
                    .child(render_site_form(
                        t,
                        l,
                        &self.site_name,
                        &self.site_url,
                        &site_name_focus,
                        &site_url_focus,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(8.))
                            .text_color(rgb(t.muted))
                            .child(tr(
                                l,
                                "channel-tabs.localNoticeDetails",
                                "Os sites ficam registrados localmente; abrir a URL externa está desativado.",
                            )),
                    )
            })
            .when(!self.conversation_issue.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(9.))
                        .text_color(rgb(t.muted))
                        .child(self.conversation_issue.clone()),
                )
            })
            .when(self.apps.is_empty(), |element| {
                element.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .text_color(rgb(t.muted))
                        .child(tr(
                            l,
                            "chat-tabs.emptyTitle",
                            "Nenhum app ou guia foi encontrado",
                        )),
                )
            })
            .child(div().flex().flex_wrap().gap(px(9.)).children(apps))
            .child(div().flex_1());

        let composer = render_composer(self, t, l, window, cx);
        let issue = if self.conversation_issue.is_empty() {
            None
        } else {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mx(px(18.))
                    .my(px(5.))
                    .px(px(9.))
                    .py(px(5.))
                    .rounded(px(4.))
                    .bg(rgb(t.surface2))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(9.))
                            .text_color(rgb(t.muted))
                            .child(self.conversation_issue.clone()),
                    )
                    .child(
                        div()
                            .id("detached-chat-issue-close")
                            .text_size(px(12.))
                            .text_color(rgb(t.muted))
                            .child("×")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.conversation_issue.clear();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            )
        };

        let client_titlebar = cfg!(target_os = "linux") && uses_client_titlebar(window);
        let window_corners = crate::ui::windowing::client_window_corner_mask(window);
        let window_corner_radius = px(12.);
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .font(crate::ui::theme::application_ui_font())
            .bg(rgb(t.surface))
            .when(window_corners.top_left, |root| {
                root.rounded_tl(window_corner_radius)
            })
            .when(window_corners.top_right, |root| {
                root.rounded_tr(window_corner_radius)
            })
            .when(window_corners.bottom_right, |root| {
                root.rounded_br(window_corner_radius)
            })
            .when(window_corners.bottom_left, |root| {
                root.rounded_bl(window_corner_radius)
            })
            .text_color(rgb(t.text))
            .when(client_titlebar, |root| {
                root.child(
                    div()
                        .h(px(MEETING_TITLEBAR_HEIGHT_POINTS))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .bg(t.app_chrome_background(false))
                        .when(window_corners.top_left, |titlebar| {
                            titlebar.rounded_tl(window_corner_radius)
                        })
                        .when(window_corners.top_right, |titlebar| {
                            titlebar.rounded_tr(window_corner_radius)
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .h_full()
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .truncate()
                                .child(self.chat_title.clone())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &gpui::MouseDownEvent, window, _| {
                                        if event.click_count > 1 {
                                            this.titlebar_press_position = None;
                                            window.zoom_window();
                                        } else {
                                            this.titlebar_press_position = Some(event.position);
                                        }
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    |this, event: &gpui::MouseMoveEvent, window, _| {
                                        if let Some(start) = this.titlebar_press_position
                                            && event.dragging()
                                            && ((event.position.x - start.x).abs() >= px(4.)
                                                || (event.position.y - start.y).abs() >= px(4.))
                                        {
                                            this.titlebar_press_position = None;
                                            window.start_window_move();
                                        }
                                    },
                                ))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        this.titlebar_press_position = None;
                                    }),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        this.titlebar_press_position = None;
                                    }),
                                ),
                        )
                        .child(client_window_controls(t, l, window, |_, window, _| {
                            window.remove_window();
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(60.))
                    .px(px(14.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(
                        div()
                            .size(px(38.))
                            .rounded_full()
                            .bg(rgb(self.tint))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .child(self.initials.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .max_w(px(320.))
                            .truncate()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.chat_title.clone()),
                    )
                    .when(!self.typing_preview.is_empty(), |header| {
                        header.child(super::chat_list_item::render_header_typing_badge(
                            t,
                            &self.chat_id,
                            &self.typing_preview,
                        ))
                    })
                    .children(tabs)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .justify_end()
                            .gap(px(12.))
                            .text_size(px(15.))
                            .text_color(rgb(t.muted))
                            .child(crate::ui::assets::fluent_icon(
                                "PersonAddRegular",
                                composer_icon_tone(t),
                                17.,
                            ))
                            .child(crate::ui::assets::fluent_icon(
                                "SearchRegular",
                                composer_icon_tone(t),
                                17.,
                            )),
                    ),
            )
            .when(self.selected_tab == "chat", |element| {
                element.child(chat_body).when(issue.is_some(), |element| {
                    element.child(issue.unwrap_or_else(|| div().into_any_element()))
                })
            })
            .when(self.selected_tab == "shared", |element| {
                element.child(shared_body)
            })
            .when(self.selected_tab == "apps", |element| {
                element.child(apps_body)
            })
            .when(self.selected_tab == "chat", |element| {
                element.child(composer)
            });
        if let Some(dialog) = &self.preview_dialog {
            root = root.child(dialog.clone());
        }
        let content = root.when(client_titlebar, |root| {
            root.child(WindowResizeHandlesView::new(true).element(window))
        });
        crate::ui::windowing::clip_client_window_corners(window, content)
    }
}

fn render_site_form(
    theme: Theme,
    locale: Locale,
    name: &str,
    url: &str,
    name_focus: &FocusHandle,
    url_focus: &FocusHandle,
    cx: &Context<ChatConversationWindow>,
) -> impl IntoElement {
    let add_enabled = !name.trim().is_empty()
        && (url.trim().starts_with("https://") || url.trim().starts_with("http://"));
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .p(px(10.))
        .rounded(px(7.))
        .bg(rgb(theme.background))
        .border_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .gap(px(5.))
                .child(text_input(
                    "detached-site-name",
                    theme,
                    locale,
                    "chat-tabs.tabName",
                    "Nome da guia",
                    name,
                    name_focus,
                    cx.listener(ChatConversationWindow::edit_site_name),
                ))
                .child(text_input(
                    "detached-site-url",
                    theme,
                    locale,
                    "chat-tabs.urlPlaceholder",
                    "https://example.com",
                    url,
                    url_focus,
                    cx.listener(ChatConversationWindow::edit_site_url),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .id("detached-site-add")
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .bg(rgb(if add_enabled {
                            theme.brand
                        } else {
                            theme.surface2
                        }))
                        .text_size(px(9.))
                        .text_color(rgb(if add_enabled {
                            theme.color_rgb("textOnAccent")
                        } else {
                            theme.muted
                        }))
                        .child(tr(locale, "chat-tabs.addTab", "Adicionar guia"))
                        .when(add_enabled, |button| button.cursor_pointer())
                        .on_click(cx.listener(|this, _, _, cx| this.add_site(cx))),
                )
                .child(
                    div()
                        .id("detached-site-cancel")
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .bg(rgb(theme.surface2))
                        .text_size(px(9.))
                        .child(tr(locale, "chat-members.cancel", "Cancelar"))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.add_site_open = false;
                            cx.notify();
                        })),
                ),
        )
}

fn text_input(
    id: &'static str,
    theme: Theme,
    locale: Locale,
    placeholder_key: &'static str,
    fallback: &'static str,
    value: &str,
    focus: &FocusHandle,
    on_key_down: impl Fn(&gpui::KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let focus_on_click = focus.clone();
    div()
        .id(id)
        .track_focus(focus)
        .h(px(31.))
        .px(px(8.))
        .rounded(px(4.))
        .bg(rgb(theme.surface2))
        .text_size(px(9.))
        .text_color(rgb(if value.is_empty() {
            theme.muted
        } else {
            theme.text
        }))
        .child(if value.is_empty() {
            tr(locale, placeholder_key, fallback)
        } else {
            SharedString::from(value.to_owned())
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus_on_click, cx);
        })
        .on_key_down(on_key_down)
}

fn render_composer(
    view: &mut ChatConversationWindow,
    theme: Theme,
    locale: Locale,
    window: &mut Window,
    cx: &mut Context<ChatConversationWindow>,
) -> impl IntoElement + 'static {
    let placeholder = tr(
        locale,
        "chat-screen.composerPlaceholder",
        "Digite uma mensagem",
    );
    let formatting_open = view.formatting_open;
    let send_enabled = !view.draft.trim().is_empty();
    let icon_tone = composer_icon_tone(theme);
    let panel_width = window.viewport_size().width / px(1.);
    let rail_inset = crate::ui::theme::chat_layout::rail_inset(panel_width);
    let available_composer_width = (panel_width - 2. * rail_inset).max(0.);
    let composer_width = available_composer_width.min(chat_layout::COMPOSER_MAX_WIDTH);
    let composer_outer_inset = rail_inset + (available_composer_width - composer_width) / 2.;
    let action_width = 4. * chat_layout::COMPOSER_ACTION_BUTTON_SIZE + 1. + 10. + 5.;
    let controls_below_input = composer_width < action_width + 120.;
    let input_width = (composer_width
        - 2.
        - if controls_below_input {
            0.
        } else {
            action_width
        })
    .max(0.);
    let (line_height, composer_height) = message_composer::input_metrics(
        &view.draft,
        input_width,
        chat_layout::COMPOSER_MIN_INPUT_HEIGHT,
        window,
    );
    if view.composer_input.is_none() {
        let change_weak = cx.entity().downgrade();
        let initial = view.draft.clone();
        view.composer_input = Some(cx.new(|field_cx| {
            TeamTextArea::new(
                field_cx,
                theme,
                locale,
                "chat-screen.composerPlaceholder",
                "Digite uma mensagem",
                initial,
                input_width,
                composer_height,
                theme.color("composerBg"),
                theme.line,
                move |text, app| {
                    if let Some(view) = change_weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.draft = text;
                            cx.notify();
                        });
                    }
                },
            )
            .with_id("detached-composer-input")
            .without_frame()
            .hide_placeholder_on_focus()
        }));
        if let Some(input) = &view.composer_input {
            let focus = input.read(cx).focus_handle(cx);
            cx.on_focus(&focus, window, |_, _, cx| cx.notify()).detach();
            cx.on_blur(&focus, window, |_, _, cx| cx.notify()).detach();
        }
    }
    let composer_input = view
        .composer_input
        .as_ref()
        .expect("detached composer input initialized")
        .clone();
    let placeholder = placeholder.to_string();
    let draft = view.draft.clone();
    composer_input.update(cx, |field, field_cx| {
        field.set_theme_locale(theme, locale, field_cx);
        field.configure_metrics(
            chat_layout::COMPOSER_FONT_SIZE,
            line_height,
            chat_layout::COMPOSER_INPUT_PADDING_X,
            chat_layout::COMPOSER_INPUT_PADDING_Y,
            field_cx,
        );
        field.configure_size(input_width, composer_height, field_cx);
        field.configure_placeholder(placeholder, field_cx);
        if field.text != draft {
            field.set_text(draft, field_cx);
        }
    });
    let composer_focused = composer_input.read(cx).focus_handle(cx).is_focused(window);
    let formatting = div().when(formatting_open, |element| {
        element.child(
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(5.))
                .gap(px(2.))
                .child(format_button(
                    "detached-format-bold",
                    crate::ui::assets::fluent_icon("TextBoldRegular", icon_tone, 15.),
                    tr(locale, "message-composer.bold", "Negrito"),
                    theme,
                    cx.listener(|this, _, _, cx| this.wrap_draft("**", "**", cx)),
                ))
                .child(format_button(
                    "detached-format-italic",
                    crate::ui::assets::fluent_icon("TextItalicRegular", icon_tone, 15.),
                    tr(locale, "message-composer.italic", "Itálico"),
                    theme,
                    cx.listener(|this, _, _, cx| this.wrap_draft("_", "_", cx)),
                ))
                .child(format_button(
                    "detached-format-underline",
                    crate::ui::assets::fluent_icon("TextUnderlineRegular", icon_tone, 15.),
                    tr(locale, "message-composer.underline", "Sublinhado"),
                    theme,
                    cx.listener(|this, _, _, cx| this.wrap_draft("<u>", "</u>", cx)),
                ))
                .child(format_button(
                    "detached-format-strike",
                    crate::ui::assets::fluent_icon("TextStrikethroughRegular", icon_tone, 15.),
                    tr(locale, "message-composer.strike", "Tachado"),
                    theme,
                    cx.listener(|this, _, _, cx| this.wrap_draft("~~", "~~", cx)),
                ))
                .child(format_button(
                    "detached-format-bulleted",
                    crate::ui::assets::fluent_icon("TextBulletListRegular", icon_tone, 15.),
                    tr(locale, "message-composer.bulleted", "Lista com marcadores"),
                    theme,
                    cx.listener(|this, _, _, cx| {
                        this.insert_draft_at_selection("\n• ", cx);
                    }),
                ))
                .child(div().flex_1())
                .child(format_button(
                    "detached-format-clear",
                    crate::ui::assets::fluent_icon("DeleteRegular", icon_tone, 15.),
                    tr(locale, "message-composer.clearDraft", "Limpar rascunho"),
                    theme,
                    cx.listener(|this, _, _, cx| {
                        this.draft.clear();
                        this.important_draft = false;
                        cx.notify();
                    }),
                )),
        )
    });
    let composer_controls = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(chat_layout::COMPOSER_ACTIONS_HEIGHT))
        .gap(px(0.))
        .child(format_icon_button(
            "detached-format-toggle",
            "TextEditStyleRegular",
            tr(
                locale,
                if formatting_open {
                    "message-composer.hideFormatting"
                } else {
                    "message-composer.showFormatting"
                },
                if formatting_open {
                    "Ocultar formatação"
                } else {
                    "Mostrar formatação"
                },
            ),
            theme,
            icon_tone,
            true,
            cx.listener(|this, _, _, cx| {
                this.formatting_open = !this.formatting_open;
                cx.notify();
            }),
        ))
        .child(format_icon_button(
            "detached-emoji-toggle",
            "EmojiRegular",
            tr(locale, "message-composer.emoji", "Emoji"),
            theme,
            icon_tone,
            true,
            cx.listener(|this, _, _, cx| {
                this.emoji_open = !this.emoji_open;
                cx.notify();
            }),
        ))
        .child(format_icon_button(
            "detached-more-options",
            "AddRegular",
            tr(locale, "message-composer.moreOptions", "Mais opções"),
            theme,
            icon_tone,
            true,
            cx.listener(|_, _, _, _| {}),
        ))
        .child(
            div()
                .flex_none()
                .w(px(1.))
                .h(px(chat_layout::COMPOSER_DIVIDER_HEIGHT))
                .mx(px(5.))
                .bg(theme.color("composerBorder")),
        )
        .child(format_icon_button(
            "detached-send",
            "SendRegular",
            tr(locale, "message-composer.send", "Enviar mensagem"),
            theme,
            if send_enabled { "brand" } else { icon_tone },
            send_enabled,
            cx.listener(|this, _, _, cx| this.send_message(cx)),
        ));
    let emoji_picker = div().when(view.emoji_open, |element| {
        element.child(
            div()
                .flex()
                .gap(px(3.))
                .p(px(7.))
                .rounded(px(7.))
                .bg(rgb(theme.surface2))
                .border_1()
                .border_color(rgb(theme.line))
                .children(
                    ["😀", "😂", "😍", "👍", "🎉", "😮"]
                        .into_iter()
                        .map(|emoji| {
                            let value = crate::domain::appearance_settings::apply_default_skin_tone(
                                emoji,
                                view.emoji_skin_tone,
                            );
                            let display = value.clone();
                            div()
                                .id(SharedString::from(format!("detached-emoji-{emoji}")))
                                .px(px(4.))
                                .text_size(px(18.))
                                .child(display)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.insert_draft_at_selection(&value, cx);
                                    this.emoji_open = false;
                                }))
                        }),
                ),
        )
    });
    let input_and_controls = if controls_below_input {
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .child(div().h(px(composer_height)).w_full().child(composer_input))
            .child(composer_controls)
            .into_any_element()
    } else {
        div()
            .flex()
            .items_center()
            .w_full()
            .min_w(px(0.))
            .pr(px(5.))
            .child(div().flex_1().min_w(px(0.)).child(composer_input))
            .child(composer_controls)
            .into_any_element()
    };
    div()
        .relative()
        .ml(px(composer_outer_inset))
        .mr(px(composer_outer_inset))
        .mb(px(crate::ui::theme::chat_layout::COMPOSER_BOTTOM_MARGIN))
        .rounded(px(crate::ui::theme::chat_layout::COMPOSER_RADIUS))
        .bg(theme.color("composerBg"))
        .border_1()
        .border_color(theme.color("composerBorder"))
        .child(formatting)
        .child(input_and_controls)
        .child(emoji_picker)
        .when(composer_focused, |panel| {
            panel.child(message_composer::focus_indicator(theme))
        })
}

fn format_button(
    id: &'static str,
    label: impl IntoElement,
    tooltip: SharedString,
    theme: Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(29.))
        .px(px(4.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .text_color(rgb(theme.muted))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
        .child(label)
        .tooltip(move |_, cx| {
            cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, tooltip.clone()))
                .into()
        })
        .on_click(on_click)
}

fn format_icon_button(
    id: &'static str,
    icon_name: &'static str,
    tooltip: SharedString,
    theme: Theme,
    tone: &str,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let tooltip = tooltip.clone();
    div()
        .id(id)
        .size(px(chat_layout::COMPOSER_ACTION_BUTTON_SIZE))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |element| {
            element
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                .on_click(on_click)
        })
        .child(crate::ui::assets::fluent_icon(
            icon_name,
            tone,
            chat_layout::COMPOSER_ACTION_ICON_SIZE,
        ))
        .tooltip(move |_, cx| {
            cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, tooltip.clone()))
                .into()
        })
}

fn composer_icon_tone(theme: Theme) -> &'static str {
    if matches!(theme.variant, crate::ui::theme::ThemeVariant::HighContrast) {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}
