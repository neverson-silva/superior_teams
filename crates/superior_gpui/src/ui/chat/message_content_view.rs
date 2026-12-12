use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::{Theme, chat_layout},
};
use gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, InteractiveText, KeyDownEvent, SharedString,
    StyledText, UnderlineStyle, div, prelude::*, px, rgb, rgba,
};
use serde_json::Value;
use std::{cell::RefCell, rc::Rc};

/// Native renderer for the persisted MessageContent JSON used by the Qt UI.
/// It keeps unknown content forward-compatible by falling back to its text,
/// code, URL, preview, or title fields.
pub struct MessageContentView {
    pub theme: Theme,
    pub locale: Locale,
    pub body: String,
    pub message_id: String,
    pub content_json: String,
    pub outgoing: bool,
    pub attachment_names: Vec<String>,
    pub quote: Option<String>,
    pub edited: bool,
    pub format_bold_markdown: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageAttachmentPreviewRequest {
    Image {
        name: String,
        path: String,
        gallery: Vec<String>,
        image_dimensions: Vec<(u32, u32)>,
        source_rect: Option<MessageImageSourceRect>,
        protected_gallery: Vec<Option<ProtectedMessageImageRequest>>,
        protected_failed: Vec<bool>,
        active_index: usize,
    },
    Pdf {
        name: String,
        path: String,
    },
    ReferenceError {
        name: String,
    },
    Media {
        name: String,
        content_type: String,
        path: String,
        playable: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageImageSourceRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectedMessageImageRequest {
    pub chat_id: String,
    pub message_id: String,
    pub source_kind: String,
    pub source_value: String,
}

struct MessageContentActions<T: 'static> {
    open_link: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    open_profile: Rc<dyn Fn(&mut T, String, String, &mut Context<T>)>,
    open_quote: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    open_file: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    open_preview: Rc<dyn Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>)>,
    retry_image: Rc<dyn Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>)>,
    image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
}

fn contains_card_block(value: &Value) -> bool {
    if let Some(items) = value.as_array() {
        return items.iter().any(contains_card_block);
    }
    if value.get("kind").and_then(Value::as_str) == Some("card") {
        return true;
    }
    ["blocks", "items", "media"].iter().any(|field| {
        value
            .get(*field)
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(contains_card_block))
    })
}

fn has_rich_card_payload(content: &Value) -> bool {
    content.get("blocks").is_some_and(contains_card_block)
        || content
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|attachments| {
                attachments
                    .iter()
                    .any(crate::domain::message_content::is_teams_card_attachment)
            })
}

impl MessageContentView {
    fn media_only(content: &Value) -> bool {
        let mut blocks = content
            .get("blocks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| {
                !block.is_null()
                    && (block.get("kind").and_then(Value::as_str) != Some("text")
                        || block
                            .get("text")
                            .and_then(Value::as_str)
                            .is_some_and(|text| !text.trim().is_empty()))
            })
            .peekable();
        blocks.peek().is_some()
            && blocks.all(|block| {
                block.get("kind").and_then(Value::as_str) == Some("image")
                    && block.get("inlineEmoji").and_then(Value::as_bool) != Some(true)
            })
    }

    /// Qt sizes the bubble from unwrapped content measured in the platform's
    /// font, then wraps the selected width. Use GPUI's text shaping for that
    /// measurement so this follows the same font actually used for rendering.
    pub(super) fn layout_metrics(&self, window: &gpui::Window) -> (bool, bool, bool, f32) {
        let content = serde_json::from_str::<Value>(&self.content_json).unwrap_or(Value::Null);
        let media_only = Self::media_only(&content);
        let has_rich_card = has_rich_card_payload(&content);
        let mut widest: f32 = 0.;
        let blocks = content
            .get("blocks")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let standalone_card = !blocks.is_empty()
            && blocks
                .iter()
                .all(|block| block.get("kind").and_then(Value::as_str) == Some("card"));
        let measure = |text: &str| measure_text(text, 14., FontWeight::NORMAL, None, window);
        let mut index = 0;
        while let Some(block) = blocks.get(index) {
            let rendered_text = block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
            let preview = block.get("preview");
            let youtube = block.get("kind").and_then(Value::as_str) == Some("link")
                && preview.is_some()
                && is_video_preview(url);
            let width = match block
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
            {
                "text" | "link" | "mention" if !youtube => {
                    let mut inline = String::new();
                    while let Some(segment) =
                        blocks.get(index).filter(|segment| is_inline_block(segment))
                    {
                        inline.push_str(
                            segment
                                .get("text")
                                .and_then(Value::as_str)
                                .filter(|text| !text.is_empty())
                                .or_else(|| segment.get("url").and_then(Value::as_str))
                                .unwrap_or_default(),
                        );
                        index += 1;
                    }
                    widest = widest.max(measure(&inline));
                    continue;
                }
                "quote" => {
                    let sender = block
                        .get("senderName")
                        .and_then(Value::as_str)
                        .unwrap_or("Mensagem citada");
                    let time = block
                        .get("time")
                        .and_then(Value::as_str)
                        .filter(|time| !time.is_empty());
                    let header =
                        time.map_or_else(|| sender.to_owned(), |time| format!("{sender} · {time}"));
                    let preview = preview.and_then(Value::as_str).unwrap_or_default();
                    (measure_text(&header, 11., FontWeight::SEMIBOLD, None, window)
                        .max(measure(preview))
                        + 30.)
                        .min(460.)
                }
                "image" => {
                    let is_gallery_image = |block: &Value| {
                        block.get("kind").and_then(Value::as_str) == Some("image")
                            && block.get("inlineEmoji").and_then(Value::as_bool) != Some(true)
                    };
                    if is_gallery_image(block)
                        && blocks.get(index + 1).is_some_and(is_gallery_image)
                    {
                        while blocks.get(index + 1).is_some_and(is_gallery_image) {
                            index += 1;
                        }
                        260.
                    } else {
                        let width = block
                            .get("width")
                            .and_then(Value::as_u64)
                            .and_then(|value| u32::try_from(value).ok())
                            .unwrap_or(0);
                        let height = block
                            .get("height")
                            .and_then(Value::as_u64)
                            .and_then(|value| u32::try_from(value).ok())
                            .unwrap_or(0);
                        super::message_image_tile::tile_size(width, height, 320., 240., 320., 126.)
                            .0
                    }
                }
                "imageGallery" => {
                    if block
                        .get("images")
                        .and_then(Value::as_array)
                        .is_some_and(|images| images.len() > 1)
                    {
                        260.
                    } else {
                        128.
                    }
                }
                "code" => 390.,
                "card" => card_intrinsic_width(block, window),
                "list" => block
                    .get("items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|item| {
                        let text = item
                            .get("blocks")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|part| {
                                part.get("text")
                                    .or_else(|| part.get("url"))
                                    .and_then(Value::as_str)
                            })
                            .collect::<String>();
                        measure(&text) + 24.
                    })
                    .fold(0., f32::max),
                "richPreview" | "link" => {
                    let value = preview.filter(|_| youtube).unwrap_or(block);
                    let title = value
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Vídeo compartilhado");
                    let description = value
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    320.0_f32.max(measure(title)).max(measure(description))
                }
                _ => measure(if rendered_text.is_empty() {
                    ["code", "url", "preview", "title"]
                        .iter()
                        .find_map(|field| block.get(field).and_then(Value::as_str))
                        .unwrap_or_default()
                } else {
                    rendered_text
                }),
            };
            widest = widest.max(width);
            index += 1;
        }
        if widest == 0. && !media_only && !self.body.trim().is_empty() {
            widest = measure(&localize_backend_text(self.locale, &self.body));
        }
        if content
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|attachments| !attachments.is_empty())
        {
            widest = widest.max(230.);
        }
        (
            media_only,
            standalone_card,
            has_rich_card,
            widest.ceil().clamp(40., 800.),
        )
    }

    pub(super) fn has_rich_card_content(&self) -> bool {
        serde_json::from_str::<Value>(&self.content_json)
            .ok()
            .is_some_and(|content| has_rich_card_payload(&content))
    }

    pub fn new(theme: Theme, locale: Locale, body: impl Into<String>) -> Self {
        Self {
            theme,
            locale,
            body: body.into(),
            message_id: String::new(),
            content_json: String::new(),
            outgoing: false,
            attachment_names: Vec::new(),
            quote: None,
            edited: false,
            format_bold_markdown: false,
        }
    }

    pub fn render_with_actions<T: 'static>(
        &self,
        cx: &Context<T>,
        on_open_link: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_profile_requested: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_quote_requested: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_file: impl Fn(&mut T, String, &mut Context<T>) + 'static,
    ) -> impl IntoElement {
        self.render_with_preview_actions(
            cx,
            on_open_link,
            on_profile_requested,
            on_quote_requested,
            on_open_file,
            |_, _, _| {},
        )
    }

    pub fn render_with_preview_actions<T: 'static>(
        &self,
        cx: &Context<T>,
        on_open_link: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_profile_requested: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_quote_requested: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_file: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_preview: impl Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>) + 'static,
    ) -> impl IntoElement {
        self.render_with_image_media(
            cx,
            "",
            "{}",
            on_open_link,
            on_profile_requested,
            on_quote_requested,
            on_open_file,
            on_open_preview,
            |_, _, _| {},
        )
    }

    /// Render with the local protected-image cache supplied by the application
    /// shell. Any missing or failed protected sources are described by
    /// [`protected_image_requests`] so the shell can start/retry network work
    /// outside the UI render pass.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_image_media<T: 'static>(
        &self,
        cx: &Context<T>,
        chat_id: &str,
        message_media_json: &str,
        on_open_link: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_profile_requested: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_quote_requested: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_file: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_preview: impl Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>) + 'static,
        on_retry_protected_image: impl Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>)
        + 'static,
    ) -> impl IntoElement {
        self.render_with_image_media_in_cache(
            cx,
            chat_id,
            message_media_json,
            None,
            on_open_link,
            on_profile_requested,
            on_quote_requested,
            on_open_file,
            on_open_preview,
            on_retry_protected_image,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_with_image_media_in_cache<T: 'static>(
        &self,
        cx: &Context<T>,
        chat_id: &str,
        message_media_json: &str,
        image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
        on_open_link: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_profile_requested: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_quote_requested: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_file: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_preview: impl Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>) + 'static,
        on_retry_protected_image: impl Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>)
        + 'static,
    ) -> impl IntoElement {
        let media_urls = serde_json::from_str::<Value>(message_media_json).unwrap_or(Value::Null);
        self.render_with_parsed_media_in_cache(
            cx,
            chat_id,
            &media_urls,
            image_cache,
            on_open_link,
            on_profile_requested,
            on_quote_requested,
            on_open_file,
            on_open_preview,
            on_retry_protected_image,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_with_parsed_media_in_cache<T: 'static>(
        &self,
        cx: &Context<T>,
        chat_id: &str,
        media_urls: &Value,
        image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
        on_open_link: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_profile_requested: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_quote_requested: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_file: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_preview: impl Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>) + 'static,
        on_retry_protected_image: impl Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>)
        + 'static,
    ) -> AnyElement {
        let content = serde_json::from_str::<Value>(&self.content_json).unwrap_or(Value::Null);
        let actions = MessageContentActions {
            open_link: Rc::new(on_open_link),
            open_profile: Rc::new(on_profile_requested),
            open_quote: Rc::new(on_quote_requested),
            open_file: Rc::new(on_open_file),
            open_preview: Rc::new(on_open_preview),
            retry_image: Rc::new(on_retry_protected_image),
            image_cache,
        };
        self.render_content(cx, chat_id, media_urls, &content, &actions, true, false)
    }

    fn render_content<T: 'static>(
        &self,
        cx: &Context<T>,
        chat_id: &str,
        media_urls: &Value,
        content: &Value,
        actions: &MessageContentActions<T>,
        top_level: bool,
        card_body: bool,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let source_blocks = content
            .get("blocks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (blocks, image_gallery_groups) = expand_image_galleries(source_blocks);
        let attachments = content
            .get("attachments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rendered_blocks: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        while index < blocks.len() {
            let block = &blocks[index];
            if block.get("kind").and_then(Value::as_str) == Some("card") {
                let heading = block
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let body =
                    self.render_content(cx, chat_id, media_urls, block, actions, false, true);
                let buttons = block
                    .get("actions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(action_index, action)| {
                        let url = action.get("url")?.as_str()?.to_owned();
                        let label = action.get("label")?.as_str()?.to_owned();
                        if !safe_http_url(&url) {
                            return None;
                        }
                        let open_link = actions.open_link.clone();
                        let open_link_from_keyboard = open_link.clone();
                        let keyboard_url = url.clone();
                        Some(
                            div()
                                .id(("message-card-action", action_index))
                                .focusable()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(5.))
                                .border_1()
                                .border_color(rgb(theme.rich_card_action_border_rgb()))
                                .bg(rgb(theme.rich_card_action_background_rgb()))
                                .text_size(px(14.))
                                .text_color(rgb(theme.rich_card_action_text_rgb()))
                                .hover(|button| {
                                    button.bg(rgb(theme.rich_card_action_hover_background_rgb()))
                                })
                                .child(styled_markdown_text(locale, &label, true))
                                .child(fluent_icon("OpenRegular", icon_tone(theme), 13.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    open_link(this, url.clone(), cx);
                                }))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _, cx| {
                                        if matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "return" | "space"
                                        ) {
                                            cx.stop_propagation();
                                            open_link_from_keyboard(this, keyboard_url.clone(), cx);
                                        }
                                    },
                                )),
                        )
                    })
                    .collect::<Vec<_>>();
                let has_body = block
                    .get("blocks")
                    .and_then(Value::as_array)
                    .is_some_and(|blocks| !blocks.is_empty());
                rendered_blocks.push(
                    div()
                        .id(("message-card", index))
                        .w_full()
                        .max_w(px(450.))
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(16.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(rgb(theme.rich_card_background_rgb()))
                        .when(!heading.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_size(px(19.))
                                    .line_height(px(25.))
                                    .text_color(rgb(theme.text))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(styled_markdown_text(locale, heading, true)),
                            )
                        })
                        .when(has_body, |card| card.child(body))
                        .when(!buttons.is_empty(), |card| {
                            card.child(div().flex().flex_wrap().gap(px(6.)).children(buttons))
                        })
                        .into_any_element(),
                );
                index += 1;
                continue;
            }
            if block.get("kind").and_then(Value::as_str) == Some("list") {
                let items = block
                    .get("items")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let ordered = block
                    .get("ordered")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let reversed = block
                    .get("reversed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut number = block
                    .get("start")
                    .and_then(Value::as_i64)
                    .unwrap_or(if reversed { items.len() as i64 } else { 1 });
                let rows = items.iter().enumerate().map(|(item_index, item)| {
                    let marker = if ordered {
                        number = item.get("value").and_then(Value::as_i64).unwrap_or(number);
                        let label = format!("{number}.");
                        number = number.saturating_add(if reversed { -1 } else { 1 });
                        label
                    } else {
                        "•".to_owned()
                    };
                    let body = self
                        .render_content(cx, chat_id, media_urls, item, actions, false, card_body);
                    div()
                        .id(("message-list-item", item_index))
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(div().flex_shrink_0().child(marker))
                        .child(div().flex_1().min_w(px(0.)).child(body))
                });
                rendered_blocks.push(
                    div()
                        .id(("message-list", index))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(rows)
                        .into_any_element(),
                );
                index += 1;
                continue;
            }
            let youtube_preview = block.get("kind").and_then(Value::as_str) == Some("link")
                && block.get("preview").is_some()
                && block
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(is_video_preview);
            if is_inline_block(block) && !youtube_preview {
                let start = index;
                while index < blocks.len() && is_inline_block(&blocks[index]) {
                    index += 1;
                }
                rendered_blocks.push(render_inline_segments(
                    &blocks[start..index],
                    locale,
                    card_body || self.format_bold_markdown,
                    cx,
                    actions.open_link.clone(),
                    actions.open_profile.clone(),
                    &self.message_id,
                    start,
                ));
                continue;
            }
            if is_renderable_image(block, image_gallery_groups[index].is_some()) {
                let start = index;
                let gallery_group = image_gallery_groups[index];
                while index < blocks.len()
                    && is_renderable_image(&blocks[index], image_gallery_groups[index].is_some())
                    && image_gallery_groups[index] == gallery_group
                {
                    index += 1;
                }
                let images = &blocks[start..index];
                let gallery_urls: Vec<String> = images
                    .iter()
                    .map(|image| resolve_image_url(image, media_urls, chat_id, &self.message_id))
                    .collect();
                let image_dimensions: Vec<(u32, u32)> = images
                    .iter()
                    .map(|image| {
                        let width = image
                            .get("width")
                            .and_then(Value::as_u64)
                            .and_then(|width| u32::try_from(width).ok())
                            .unwrap_or_default();
                        let height = image
                            .get("height")
                            .and_then(Value::as_u64)
                            .and_then(|height| u32::try_from(height).ok())
                            .unwrap_or_default();
                        (width, height)
                    })
                    .collect();
                let protected_gallery: Vec<Option<ProtectedMessageImageRequest>> = images
                    .iter()
                    .map(|image| protected_image_request(image, chat_id, &self.message_id))
                    .collect();
                let protected_failed: Vec<bool> = images
                    .iter()
                    .map(|image| {
                        protected_image_failed(image, media_urls, chat_id, &self.message_id)
                    })
                    .collect();
                let gallery = div()
                    .id(SharedString::from(format!("message-image-gallery-{start}")))
                    .flex()
                    .when(images.len() > 1, |gallery| {
                        gallery.grid().grid_cols(2).w(px(260.)).max_w_full()
                    })
                    .gap(px(4.))
                    .children(images.iter().enumerate().map(|(gallery_index, image)| {
                        let url = resolve_image_url(image, media_urls, chat_id, &self.message_id);
                        let alt = image
                            .get("alt")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let natural_width = image
                            .get("width")
                            .and_then(Value::as_u64)
                            .and_then(|width| u32::try_from(width).ok())
                            .unwrap_or_default();
                        let natural_height = image
                            .get("height")
                            .and_then(Value::as_u64)
                            .and_then(|height| u32::try_from(height).ok())
                            .unwrap_or_default();
                        let tile = super::message_image_tile::MessageImageTile {
                            theme,
                            locale,
                            source_url: url.clone(),
                            alt_text: localize_backend_text(locale, &alt),
                            gallery: gallery_urls.clone(),
                            is_gallery: gallery_group.is_some() || images.len() > 1,
                            gallery_index,
                        };
                        let retry_image = actions.retry_image.clone();
                        let protected_request = protected_gallery[gallery_index].clone();
                        let tile = tile.render_with_protected_retry_in_cache(
                            cx,
                            natural_width,
                            natural_height,
                            protected_failed[gallery_index],
                            protected_request,
                            actions.image_cache.clone(),
                            move |this, request, cx| retry_image(this, request, cx),
                        );
                        let request = MessageAttachmentPreviewRequest::Image {
                            name: alt.clone(),
                            path: url,
                            gallery: gallery_urls.clone(),
                            image_dimensions: image_dimensions.clone(),
                            source_rect: None,
                            protected_gallery: protected_gallery.clone(),
                            protected_failed: protected_failed.clone(),
                            active_index: gallery_index,
                        };
                        let captured_bounds = Rc::new(RefCell::new(None));
                        let open_preview = actions.open_preview.clone();
                        let open_preview_key = open_preview.clone();
                        let key_request = request.clone();
                        let key_bounds = captured_bounds.clone();
                        let click_bounds = captured_bounds.clone();
                        let prepaint_bounds = captured_bounds.clone();
                        let open_element = div()
                            .on_children_prepainted(move |children, _, _| {
                                if let Some(bounds) = children.first() {
                                    // Capture the laid-out thumbnail rectangle through GPUI's
                                    // built-in prepaint hook. This keeps the viewer's origin
                                    // geometry without manually forwarding Element phases.
                                    *prepaint_bounds.borrow_mut() = Some(MessageImageSourceRect {
                                        x: (bounds.origin.x / px(1.)).round() as i32,
                                        y: (bounds.origin.y / px(1.)).round() as i32,
                                        width: (bounds.size.width / px(1.)).round().max(1.) as u32,
                                        height: (bounds.size.height / px(1.)).round().max(1.)
                                            as u32,
                                    });
                                }
                            })
                            .id(SharedString::from(format!(
                                "message-image-open-{}-{}",
                                self.message_id,
                                start + gallery_index
                            )))
                            .cursor_pointer()
                            .focusable()
                            .child(tile)
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                if event.keystroke.key == "enter" || event.keystroke.key == "return"
                                {
                                    let mut request = key_request.clone();
                                    if let MessageAttachmentPreviewRequest::Image {
                                        source_rect,
                                        ..
                                    } = &mut request
                                    {
                                        *source_rect = *key_bounds.borrow();
                                    }
                                    open_preview_key(this, request, cx);
                                }
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut request = request.clone();
                                if let MessageAttachmentPreviewRequest::Image {
                                    source_rect, ..
                                } = &mut request
                                {
                                    *source_rect = *click_bounds.borrow();
                                }
                                open_preview(this, request, cx);
                            }));
                        open_element.into_any_element()
                    }))
                    .into_any_element();
                rendered_blocks.push(gallery);
            } else {
                let rendered = div()
                    .id(("message-content-block", index))
                    .child(render_block(block, theme, locale, self.outgoing, card_body));
                let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
                if (youtube_preview
                    || block.get("kind").and_then(Value::as_str) == Some("richPreview"))
                    && safe_http_url(url)
                {
                    let url = url.to_owned();
                    let open_link = actions.open_link.clone();
                    rendered_blocks.push(
                        div()
                            .id(SharedString::from(format!(
                                "message-rich-preview-{}-{index}",
                                self.message_id
                            )))
                            .cursor_pointer()
                            .child(rendered)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                open_link(this, url.clone(), cx);
                            }))
                            .into_any_element(),
                    );
                } else if block.get("kind").and_then(Value::as_str) == Some("quote")
                    && let Some(message_id) = block
                        .get("messageId")
                        .or_else(|| block.get("message_id"))
                        .and_then(Value::as_str)
                        .filter(|message_id| !message_id.is_empty())
                {
                    let message_id = message_id.to_owned();
                    let jump_to_message = actions.open_quote.clone();
                    rendered_blocks.push(
                        div()
                            .id(SharedString::from(format!(
                                "message-quote-{}-{index}",
                                self.message_id
                            )))
                            .cursor_pointer()
                            .child(rendered)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                jump_to_message(this, message_id.clone(), cx);
                            }))
                            .into_any_element(),
                    );
                } else {
                    rendered_blocks.push(rendered.into_any_element());
                }
                index += 1;
            }
        }
        if top_level
            && let Some(body) = body_fallback_if_needed(rendered_blocks.is_empty(), &self.body)
        {
            rendered_blocks.push(
                div()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .child(styled_markdown_text(
                        locale,
                        body,
                        self.format_bold_markdown,
                    ))
                    .into_any_element(),
            );
        }
        let attachment_rows = attachments
            .iter()
            .enumerate()
            .filter(|(_, attachment)| {
                !crate::domain::message_content::is_teams_card_attachment(attachment)
            })
            .map(|(attachment_index, attachment)| {
                let name = attachment
                    .get("name")
                    .or_else(|| attachment.get("fileName"))
                    .and_then(Value::as_str)
                    .unwrap_or("Arquivo compartilhado");
                let content_type = attachment
                    .get("contentType")
                    .or_else(|| attachment.get("contenttype"))
                    .or_else(|| attachment.get("mimeType"))
                    .and_then(Value::as_str)
                    .unwrap_or("Arquivo compartilhado");
                let kind = content_type.to_ascii_lowercase();
                let lower_name = name.to_ascii_lowercase();
                let path = attachment
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|path| !path.trim().is_empty())
                    .or_else(|| attachment.get("url").and_then(Value::as_str))
                    .unwrap_or_default();
                let shared_url = attachment
                    .get("webUrl")
                    .and_then(Value::as_str)
                    .filter(|url| !url.trim().is_empty())
                    .or_else(|| attachment.get("contentUrl").and_then(Value::as_str))
                    .unwrap_or_default();
                let is_reference = kind == "reference";
                let is_pdf = kind == "application/pdf" || lower_name.ends_with(".pdf");
                let is_media = kind.starts_with("video/") || kind.starts_with("audio/");
                let icon = if kind.starts_with("video/") {
                    "Video20Filled"
                } else if is_pdf {
                    "DocumentTextRegular"
                } else {
                    "DocumentRegular"
                };
                let action_icon = if is_reference || is_pdf {
                    "OpenRegular"
                } else if is_media {
                    "PlayFilled"
                } else {
                    "ArrowDownloadRegular"
                };
                let action = if is_reference {
                    if let Some(url) = safe_sharepoint_file_url(shared_url) {
                        let url = url.to_owned();
                        let open_link = actions.open_link.clone();
                        div()
                            .id(SharedString::from(format!(
                                "message-attachment-open-{}-{attachment_index}",
                                self.message_id
                            )))
                            .px(px(7.))
                            .cursor_pointer()
                            .child(fluent_icon(action_icon, icon_tone(theme), 16.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                open_link(this, url.clone(), cx);
                            }))
                            .into_any_element()
                    } else {
                        let request = MessageAttachmentPreviewRequest::ReferenceError {
                            name: name.to_owned(),
                        };
                        let open_preview = actions.open_preview.clone();
                        div()
                            .id(SharedString::from(format!(
                                "message-attachment-open-{}-{attachment_index}",
                                self.message_id
                            )))
                            .px(px(7.))
                            .cursor_pointer()
                            .child(fluent_icon("ErrorCircleRegular", icon_tone(theme), 16.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                open_preview(this, request.clone(), cx);
                            }))
                            .into_any_element()
                    }
                } else if is_pdf {
                    let open_preview = actions.open_preview.clone();
                    let request = MessageAttachmentPreviewRequest::Pdf {
                        name: name.to_owned(),
                        path: path.to_owned(),
                    };
                    div()
                        .id(SharedString::from(format!(
                            "message-attachment-open-{}-{attachment_index}",
                            self.message_id
                        )))
                        .px(px(7.))
                        .cursor_pointer()
                        .child(fluent_icon(action_icon, icon_tone(theme), 16.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            open_preview(this, request.clone(), cx);
                        }))
                        .into_any_element()
                } else if is_media {
                    let open_preview = actions.open_preview.clone();
                    let request = MessageAttachmentPreviewRequest::Media {
                        name: name.to_owned(),
                        content_type: content_type.to_owned(),
                        path: path.to_owned(),
                        playable: local_media_path(path),
                    };
                    div()
                        .id(SharedString::from(format!(
                            "message-attachment-open-{}-{attachment_index}",
                            self.message_id
                        )))
                        .px(px(7.))
                        .cursor_pointer()
                        .child(fluent_icon(action_icon, icon_tone(theme), 16.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            open_preview(this, request.clone(), cx);
                        }))
                        .into_any_element()
                } else {
                    let name = name.to_owned();
                    let open_file = actions.open_file.clone();
                    div()
                        .id(SharedString::from(format!(
                            "message-attachment-open-{}-{attachment_index}",
                            self.message_id
                        )))
                        .px(px(7.))
                        .cursor_pointer()
                        .child(fluent_icon(action_icon, icon_tone(theme), 16.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            open_file(this, name.clone(), cx);
                        }))
                        .into_any_element()
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(54.))
                    .px(px(9.))
                    .rounded(px(5.))
                    .bg(rgb(theme.color_rgb("surface3")))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .child(fluent_icon(icon, icon_tone(theme), 17.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(localize_backend_text(locale, name)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(content_type.to_owned()),
                            ),
                    )
                    .child(action)
                    .into_any_element()
            });
        let fallback_attachments = if top_level && attachments.is_empty() {
            self.attachment_names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let name_for_action = name.clone();
                    let open_file = actions.open_file.clone();
                    div()
                        .id(SharedString::from(format!(
                            "message-attachment-fallback-{}-{index}",
                            self.message_id
                        )))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .p(px(9.))
                        .rounded(px(5.))
                        .bg(rgb(theme.surface2))
                        .child(div().text_color(rgb(theme.brand_bright)).child("▤"))
                        .child(div().flex_1().text_size(px(10.)).child(name.clone()))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "message-attachment-fallback-open-{}-{index}",
                                    self.message_id
                                )))
                                .px(px(7.))
                                .text_color(rgb(theme.brand_bright))
                                .cursor_pointer()
                                .child("↓")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    open_file(this, name_for_action.clone(), cx);
                                })),
                        )
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let meeting_blocks = content
            .get("meetingEvent")
            .filter(|event| !event.is_null() && event.as_bool() != Some(false))
            .map(|event| {
                render_block(
                    &serde_json::json!({"kind":"systemEvent", "event":event}),
                    theme,
                    locale,
                    self.outgoing,
                    card_body,
                )
            });

        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(if card_body { 15. } else { 14. }))
            .line_height(px(if card_body { 22. } else { 20. }))
            .text_color(theme.color(if self.outgoing {
                "messageOutgoingText"
            } else {
                "messageIncomingText"
            }))
            .when(top_level && self.quote.is_some(), |element| {
                element.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .border_l_2()
                        .border_color(rgb(theme.brand_bright))
                        .bg(rgb(theme.surface2))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(self.quote.clone().unwrap_or_default()),
                )
            })
            .children(rendered_blocks)
            .children(attachment_rows)
            .children(fallback_attachments)
            .when(meeting_blocks.is_some(), |element| {
                element.child(meeting_blocks.unwrap_or_else(|| div().into_any_element()))
            })
            .when(top_level && self.edited, |element| {
                element.child(
                    div()
                        .text_size(px(9.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "message-edited.label", "Editada")),
                )
            })
            .into_any_element()
    }

    /// Enumerate message-image requests without starting I/O. The shell can
    /// submit them through `AppBackend::load_message_image` when its message
    /// projection changes, then pass `message_media_json` to
    /// [`render_with_image_media`].
    pub fn protected_image_requests(&self, chat_id: &str) -> Vec<ProtectedMessageImageRequest> {
        let Ok(content) = serde_json::from_str::<Value>(&self.content_json) else {
            return Vec::new();
        };
        let source_blocks = content
            .get("blocks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (blocks, image_gallery_groups) = expand_image_galleries(source_blocks);
        blocks
            .iter()
            .enumerate()
            .filter(|(index, block)| {
                is_renderable_image(block, image_gallery_groups[*index].is_some())
            })
            .map(|(_, block)| block)
            .chain(blocks.iter().flat_map(nested_image_blocks))
            .filter_map(|block| protected_image_request(block, chat_id, &self.message_id))
            .collect()
    }

    pub fn failed_protected_image_requests(
        &self,
        chat_id: &str,
        message_media_json: &str,
    ) -> Vec<ProtectedMessageImageRequest> {
        let Ok(media_urls) = serde_json::from_str::<Value>(message_media_json) else {
            return Vec::new();
        };
        let Ok(content) = serde_json::from_str::<Value>(&self.content_json) else {
            return Vec::new();
        };
        let source_blocks = content
            .get("blocks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (blocks, image_gallery_groups) = expand_image_galleries(source_blocks);
        blocks
            .iter()
            .enumerate()
            .filter(|(index, block)| {
                is_renderable_image(block, image_gallery_groups[*index].is_some())
            })
            .map(|(_, block)| block)
            .chain(blocks.iter().flat_map(nested_image_blocks))
            .filter_map(|block| {
                protected_image_request(block, chat_id, &self.message_id).filter(|_| {
                    protected_image_failed(block, &media_urls, chat_id, &self.message_id)
                })
            })
            .collect()
    }
}

fn nested_image_blocks(block: &Value) -> Vec<&Value> {
    fn children<'a>(container: &'a Value, images: &mut Vec<&'a Value>) {
        for child in container
            .get("blocks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match child.get("kind").and_then(Value::as_str) {
                Some("image") => images.push(child),
                Some("card") => children(child, images),
                Some("list") => {
                    for item in child
                        .get("items")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        children(item, images);
                    }
                }
                _ => {}
            }
        }
    }
    let mut images = Vec::new();
    match block.get("kind").and_then(Value::as_str) {
        Some("card") => children(block, &mut images),
        Some("list") => {
            for item in block
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                children(item, &mut images);
            }
        }
        _ => {}
    }
    images
}

fn icon_tone(theme: Theme) -> &'static str {
    if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}

/// Expand the QML `imageGallery` block into its image tiles while retaining a
/// sidecar group id so adjacent standalone image blocks remain separate.
fn expand_image_galleries(blocks: Vec<Value>) -> (Vec<Value>, Vec<Option<usize>>) {
    let mut expanded = Vec::new();
    let mut gallery_groups = Vec::new();
    for (block_index, block) in blocks.into_iter().enumerate() {
        if block.get("kind").and_then(Value::as_str) != Some("imageGallery") {
            expanded.push(block);
            gallery_groups.push(None);
            continue;
        }
        let Some(images) = block.get("images").and_then(Value::as_array) else {
            expanded.push(block);
            gallery_groups.push(None);
            continue;
        };
        for image in images {
            let image = match image {
                Value::Object(object) => {
                    let mut object = object.clone();
                    object
                        .entry("kind")
                        .or_insert_with(|| Value::String("image".into()));
                    Value::Object(object)
                }
                Value::String(url) => serde_json::json!({"kind": "image", "url": url}),
                _ => continue,
            };
            expanded.push(image);
            gallery_groups.push(Some(block_index));
        }
    }
    (expanded, gallery_groups)
}

fn is_renderable_image(block: &Value, is_gallery: bool) -> bool {
    block.get("kind").and_then(Value::as_str) == Some("image")
        && (is_gallery || block.get("inlineEmoji").and_then(Value::as_bool) != Some(true))
}

fn preview_thumbnail(source: Option<&str>) -> String {
    source
        .filter(|source| !source.trim().is_empty())
        .map(super::resolve_chat_asset_path)
        .unwrap_or_else(|| super::resolve_chat_asset_path("assets/mock/wide.svg"))
}

fn local_media_path(path: &str) -> bool {
    let path = path.trim().to_ascii_lowercase();
    path.starts_with("file:") || path.starts_with("qrc:") || path.starts_with("assets/")
}

fn image_url(block: &Value) -> String {
    let source = block
        .get("url")
        .or_else(|| block.get("source").and_then(|source| source.get("url")))
        .and_then(Value::as_str)
        .unwrap_or_default();
    super::resolve_chat_asset_path(source)
}

fn resolve_image_url(block: &Value, media_urls: &Value, chat_id: &str, message_id: &str) -> String {
    let Some(request) = protected_image_request(block, chat_id, message_id) else {
        return image_url(block);
    };
    let key = serde_json::to_string(&[
        request.chat_id.as_str(),
        request.message_id.as_str(),
        request.source_kind.as_str(),
        request.source_value.as_str(),
    ])
    .unwrap_or_default();
    media_urls
        .get(key.as_str())
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty() && *url != "error")
        .unwrap_or_default()
        .to_owned()
}

fn protected_image_failed(
    block: &Value,
    media_urls: &Value,
    chat_id: &str,
    message_id: &str,
) -> bool {
    let Some(request) = protected_image_request(block, chat_id, message_id) else {
        return false;
    };
    let key = serde_json::to_string(&[
        request.chat_id.as_str(),
        request.message_id.as_str(),
        request.source_kind.as_str(),
        request.source_value.as_str(),
    ])
    .unwrap_or_default();
    media_urls.get(key.as_str()).and_then(Value::as_str) == Some("error")
}

fn protected_image_request(
    block: &Value,
    chat_id: &str,
    message_id: &str,
) -> Option<ProtectedMessageImageRequest> {
    if chat_id.is_empty() || message_id.is_empty() {
        return None;
    }
    let source = block.get("source")?;
    let kind = source.get("kind")?.as_str()?;
    let (source_kind, source_value) = match kind {
        "hosted" => ("hosted", source.get("id")?.as_str()?.trim().to_owned()),
        "teams" => {
            let url = source.get("url")?.as_str()?.trim();
            if !is_protected_teams_image_url(url) {
                return None;
            }
            ("teams", url.to_owned())
        }
        "public" => {
            let url = source.get("url")?.as_str()?.trim();
            if !is_public_message_image_url(url) {
                return None;
            }
            ("public", url.to_owned())
        }
        _ => return None,
    };
    if source_value.is_empty() {
        return None;
    }
    Some(ProtectedMessageImageRequest {
        chat_id: chat_id.to_owned(),
        message_id: message_id.to_owned(),
        source_kind: source_kind.to_owned(),
        source_value,
    })
}

fn is_protected_teams_image_url(raw_url: &str) -> bool {
    let Ok(url) = url::Url::parse(raw_url) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = url.path();
    host == "graph.microsoft.com"
        || (host.ends_with(".asm.skype.com") && path.starts_with("/v1/objects/"))
        || crate::infrastructure::remote::message_content::is_teams_asyncgw_card_image_url(raw_url)
        || crate::infrastructure::remote::message_content::is_teams_asyncgw_urlp_image_url(raw_url)
        || crate::infrastructure::remote::message_content::is_teams_cdn_image_url(raw_url)
}

fn is_public_message_image_url(raw_url: &str) -> bool {
    let Ok(url) = url::Url::parse(raw_url) else {
        return false;
    };
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    host == "giphy.com"
        || host.ends_with(".giphy.com")
        || host == "tenor.com"
        || host.ends_with(".tenor.com")
}

fn is_inline_block(block: &Value) -> bool {
    matches!(
        block.get("kind").and_then(Value::as_str),
        Some("text" | "link" | "mention")
    )
}

enum InlineAction {
    Link(String),
    Profile {
        user_id: String,
        display_name: String,
    },
}

fn render_inline_segments<T: 'static>(
    blocks: &[Value],
    locale: Locale,
    strong_markdown: bool,
    cx: &Context<T>,
    on_open_link: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    on_profile_requested: Rc<dyn Fn(&mut T, String, String, &mut Context<T>)>,
    message_id: &str,
    index: usize,
) -> AnyElement {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut ranges = Vec::new();
    let mut actions = Vec::new();
    for block in blocks {
        let kind = block
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
        let label = block
            .get("text")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or(url);
        let start = text.len();
        let localized = localize_backend_text(locale, label);
        let (localized, strong_ranges) = if strong_markdown {
            strip_markdown_bold(&localized)
        } else {
            (localized, Vec::new())
        };
        text.push_str(&localized);
        let range = start..text.len();
        highlights.extend(strong_ranges.into_iter().map(|strong_range| {
            (
                (start + strong_range.start)..(start + strong_range.end),
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            )
        }));
        if range.is_empty() {
            continue;
        }
        match kind {
            "mention" => {
                highlights.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(rgb(chat_layout::INLINE_MENTION_COLOR).into()),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                ));
                let display_name = label.strip_prefix('@').unwrap_or(label);
                if !display_name.eq_ignore_ascii_case("everyone")
                    && !display_name.eq_ignore_ascii_case("todos")
                    && !display_name.is_empty()
                    && let Some(user_id) = block
                        .get("userId")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                {
                    ranges.push(range);
                    actions.push(InlineAction::Profile {
                        user_id: user_id.to_owned(),
                        display_name: display_name.to_owned(),
                    });
                }
            }
            "link" if safe_http_url(url) => {
                highlights.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(rgb(chat_layout::INLINE_LINK_COLOR).into()),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.),
                            color: None,
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                ));
                ranges.push(range);
                actions.push(InlineAction::Link(url.to_owned()));
            }
            _ => {}
        }
    }
    let text = StyledText::new(text).with_highlights(merge_highlights(highlights));
    if actions.is_empty() {
        text.into_any_element()
    } else {
        let view = cx.entity().downgrade();
        InteractiveText::new(
            SharedString::from(format!("message-inline-{message_id}-{index}")),
            text,
        )
        .on_click(ranges, move |range_index, _, app| {
            let _ = view.update(app, |this, cx| match &actions[range_index] {
                InlineAction::Link(url) => on_open_link(this, url.clone(), cx),
                InlineAction::Profile {
                    user_id,
                    display_name,
                } => on_profile_requested(this, user_id.clone(), display_name.clone(), cx),
            });
        })
        .into_any_element()
    }
}

fn merge_highlights(
    highlights: Vec<(std::ops::Range<usize>, HighlightStyle)>,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut boundaries = highlights
        .iter()
        .flat_map(|(range, _)| [range.start, range.end])
        .collect::<Vec<_>>();
    boundaries.sort_unstable();
    boundaries.dedup();

    let mut merged: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for pair in boundaries.windows(2) {
        let start = pair[0];
        let end = pair[1];
        let mut style = HighlightStyle::default();
        let mut has_style = false;
        for (range, next) in &highlights {
            if range.start >= end || range.end <= start {
                continue;
            }
            has_style = true;
            style.color = next.color.or(style.color);
            style.font_weight = match (style.font_weight, next.font_weight) {
                (Some(FontWeight::BOLD), _) | (_, Some(FontWeight::BOLD)) => Some(FontWeight::BOLD),
                (_, weight) => weight.or(style.font_weight),
            };
            style.font_style = next.font_style.or(style.font_style);
            style.background_color = next.background_color.or(style.background_color);
            style.underline = next.underline.or(style.underline);
            style.strikethrough = next.strikethrough.or(style.strikethrough);
            style.fade_out = next.fade_out.or(style.fade_out);
        }
        if !has_style {
            continue;
        }
        if let Some((previous_range, previous_style)) = merged.last_mut()
            && previous_range.end == start
            && *previous_style == style
        {
            previous_range.end = end;
        } else {
            merged.push((start..end, style));
        }
    }
    merged
}

fn body_fallback_if_needed(rendered_blocks_empty: bool, body: &str) -> Option<&str> {
    (rendered_blocks_empty && !body.trim().is_empty()).then_some(body)
}

pub(super) fn localize_backend_text(locale: Locale, value: &str) -> String {
    let mut remaining = value;
    let mut output = String::new();
    while let Some(start) = remaining.find("⟪i18n:") {
        output.push_str(&remaining[..start]);
        let token_start = start + "⟪i18n:".len();
        let Some(end) = remaining[token_start..].find("⟫") else {
            output.push_str(&remaining[start..]);
            return output;
        };
        let key = &remaining[token_start..token_start + end];
        output.push_str(&tr(locale, key, key));
        remaining = &remaining[token_start + end + "⟫".len()..];
    }
    output.push_str(remaining);
    output
}

fn styled_markdown_text(locale: Locale, value: &str, strong_markdown: bool) -> StyledText {
    let localized = localize_backend_text(locale, value);
    let (text, ranges) = if strong_markdown {
        strip_markdown_bold(&localized)
    } else {
        (localized, Vec::new())
    };
    StyledText::new(text).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
        )
    }))
}

/// Removes paired Markdown strong markers while retaining byte ranges for GPUI styling.
/// Unmatched or empty markers stay visible so incomplete text is not silently changed.
fn strip_markdown_bold(value: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut output = String::with_capacity(value.len());
    let mut ranges = Vec::new();
    let mut cursor = 0;

    while let Some(relative_open) = value[cursor..].find("**") {
        let open = cursor + relative_open;
        output.push_str(&value[cursor..open]);
        let content_start = open + 2;
        let Some(relative_close) = value[content_start..].find("**") else {
            output.push_str(&value[open..]);
            return (output, ranges);
        };
        let close = content_start + relative_close;
        if close == content_start {
            output.push_str("****");
            cursor = close + 2;
            continue;
        }

        let start = output.len();
        output.push_str(&value[content_start..close]);
        let end = output.len();
        ranges.push(start..end);
        cursor = close + 2;
    }

    output.push_str(&value[cursor..]);
    (output, ranges)
}

#[derive(gpui::IntoElement)]
struct CodeBlock {
    source: SharedString,
    language: SharedString,
    theme: Theme,
    locale: Locale,
    outgoing: bool,
}

const CODE_FONT_SIZE: f32 = 12.;
const CODE_LINE_HEIGHT: f32 = 19.;
const CODE_PREVIEW_LINES: usize = 16;
const CODE_HORIZONTAL_PADDING: f32 = 12.;
const CODE_FONT: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "monospace"
};

#[derive(Default)]
struct CodePanelState {
    copy_generation: u64,
    copied: bool,
    expanded: bool,
}

impl gpui::RenderOnce for CodeBlock {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        use crate::ui::teams::TeamTextArea;
        use std::hash::{DefaultHasher, Hash, Hasher};

        let theme = self.theme;
        let locale = self.locale;
        let state =
            window.use_keyed_state("message-code-panel", cx, |_, _| CodePanelState::default());
        let copied = state.read(cx).copied;
        let expanded = state.read(cx).expanded;
        let line_count = self.source.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let visible_lines = if expanded {
            line_count
        } else {
            line_count.min(CODE_PREVIEW_LINES)
        };
        let height = visible_lines as f32 * CODE_LINE_HEIGHT;
        let mut content_key = DefaultHasher::new();
        (&self.source, &self.language, self.outgoing).hash(&mut content_key);
        let content_key = content_key.finish() as usize;
        let metrics =
            window.use_keyed_state(("message-code-width", content_key), cx, |window, _| {
                measure_text(
                    &self.source,
                    CODE_FONT_SIZE,
                    FontWeight::NORMAL,
                    Some(CODE_FONT),
                    window,
                )
                .ceil()
                .max(1.)
            });
        let width = *metrics.read(cx);
        let input = window.use_keyed_state(("message-code-editor", content_key), cx, |_, cx| {
            TeamTextArea::new(
                cx,
                theme,
                locale,
                "",
                "",
                self.source.to_string(),
                width,
                height,
                rgba(0),
                theme.line,
                |_, _| {},
            )
            .with_text_metrics(CODE_FONT_SIZE, CODE_LINE_HEIGHT)
            .with_code(self.language.to_string(), self.outgoing, cx)
        });
        input.update(cx, |field, cx| {
            field.set_theme_locale(theme, locale, cx);
            field.configure_size(width, height, cx);
        });

        let language = match self.language.as_ref() {
            "" | "plaintext" | "text" | "code" => {
                tr(locale, "message-content.plainCode", "Texto simples")
            }
            other => SharedString::from(other.to_owned()),
        };
        let copy_state = state.clone();
        let source = self.source.clone();
        let copy = move |cx: &mut gpui::App| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(source.to_string()));
            copy_state.update(cx, |state, cx| {
                state.copy_generation = state.copy_generation.wrapping_add(1);
                state.copied = true;
                cx.notify();
                let generation = state.copy_generation;
                cx.spawn(async move |view, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1400))
                        .await;
                    let _ = view.update(cx, |state, cx| {
                        if state.copy_generation == generation {
                            state.copied = false;
                            cx.notify();
                        }
                    });
                })
                .detach();
            });
        };
        let expand = move |cx: &mut gpui::App| {
            state.update(cx, |state, cx| {
                state.expanded = !state.expanded;
                cx.notify();
            });
        };

        div()
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(34.))
                    .px(px(8.))
                    .bg(theme.color("surface3"))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .pl(px(4.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.muted))
                            .child(language),
                    )
                    .when(line_count > CODE_PREVIEW_LINES, |header| {
                        header.child(code_control(
                            "message-code-expand",
                            tr(
                                locale,
                                if expanded {
                                    "message-content.collapseCode"
                                } else {
                                    "message-content.expandCode"
                                },
                                if expanded { "Recolher" } else { "Expandir" },
                            ),
                            if expanded {
                                "ChevronUpRegular"
                            } else {
                                "ChevronDownRegular"
                            },
                            theme,
                            expand,
                        ))
                    })
                    .child(
                        div()
                            .min_w(px(89.))
                            .flex()
                            .justify_end()
                            .child(code_control(
                                "message-code-copy",
                                if copied {
                                    tr(locale, "message-content.copied", "Copiado")
                                } else {
                                    tr(locale, "message-content.copy", "Copiar")
                                },
                                if copied {
                                    "CheckmarkRegular"
                                } else {
                                    "CopyRegular"
                                },
                                theme,
                                copy,
                            )),
                    ),
            )
            .child(
                div()
                    .id("message-code-horizontal-scroll")
                    .min_w(px(0.))
                    .overflow_x_scroll()
                    .child(
                        div()
                            .w(px(width + CODE_HORIZONTAL_PADDING * 2.))
                            .px(px(CODE_HORIZONTAL_PADDING))
                            .py(px(10.))
                            .child(input),
                    ),
            )
    }
}

fn code_control(
    id: &'static str,
    label: SharedString,
    icon: &'static str,
    theme: Theme,
    action: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let action = Rc::new(action);
    let keyboard_action = action.clone();
    div()
        .id(id)
        .focusable()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(6.))
        .py(px(4.))
        .rounded(px(5.))
        .cursor_pointer()
        .text_size(px(11.))
        .text_color(rgb(theme.text))
        .hover(|button| button.bg(rgb(theme.surface2)))
        .child(fluent_icon(icon, icon_tone(theme), 14.))
        .child(label)
        .on_click(move |_, _, cx| action(cx))
        .on_key_down(move |event, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "return" | "space") {
                cx.stop_propagation();
                keyboard_action(cx);
            }
        })
}

fn measure_text(
    text: &str,
    font_size: f32,
    weight: FontWeight,
    family: Option<&str>,
    window: &gpui::Window,
) -> f32 {
    let style = window.text_style();
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut run = style.to_run(line.len());
            run.font.weight = weight;
            if let Some(family) = family {
                run.font.family = SharedString::from(family.to_owned());
            }
            window
                .text_system()
                .layout_line(
                    SharedString::from(line.to_owned()),
                    px(font_size),
                    &[run],
                    None,
                )
                .width
                / px(1.)
        })
        .fold(0., f32::max)
}

fn card_intrinsic_width(block: &Value, window: &gpui::Window) -> f32 {
    fn collect(block: &Value, window: &gpui::Window, widest: &mut f32) {
        for (field, size, weight) in [
            ("title", 19., FontWeight::SEMIBOLD),
            ("text", 15., FontWeight::NORMAL),
            ("label", 14., FontWeight::MEDIUM),
        ] {
            if let Some(text) = block.get(field).and_then(Value::as_str) {
                *widest = (*widest).max(measure_text(text, size, weight, None, window));
            }
        }
        for field in ["blocks", "actions", "items"] {
            if let Some(children) = block.get(field).and_then(Value::as_array) {
                for child in children {
                    collect(child, window, widest);
                }
            }
        }
    }

    let mut widest = 0.;
    collect(block, window, &mut widest);
    (widest + 40.).ceil().clamp(220., 450.)
}

fn render_block(
    block: &Value,
    theme: Theme,
    locale: Locale,
    outgoing: bool,
    card_body: bool,
) -> AnyElement {
    let text_color = theme.color(if outgoing {
        "messageOutgoingText"
    } else {
        "messageIncomingText"
    });
    let kind = block
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = block
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "text" => div()
            .text_size(px(if card_body { 15. } else { 14. }))
            .line_height(px(if card_body { 22. } else { 20. }))
            .text_color(text_color)
            .child(localize_backend_text(locale, text))
            .into_any_element(),
        "mention" => div()
            .text_size(px(if card_body { 15. } else { 14. }))
            .line_height(px(if card_body { 22. } else { 20. }))
            .text_color(rgb(theme.brand_bright))
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(localize_backend_text(locale, text))
            .into_any_element(),
        "richPreview" => super::message_link_preview::MessageLinkPreview {
            url: block
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            title: block
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Vídeo compartilhado")
                .to_owned(),
            description: block
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            thumbnail: preview_thumbnail(block.get("thumbnail").and_then(Value::as_str)),
        }
        .render(theme)
        .into_any_element(),
        "link" => {
            let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
            let label = if text.is_empty() { url } else { text };
            let preview = block.get("preview");
            if is_video_preview(url) && preview.is_some() {
                let preview = preview.unwrap_or(&Value::Null);
                super::message_link_preview::MessageLinkPreview {
                    url: url.to_owned(),
                    title: preview
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(text)
                        .to_owned(),
                    description: preview
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    thumbnail: preview_thumbnail(preview.get("thumbnail").and_then(Value::as_str)),
                }
                .render(theme)
                .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(14.))
                    .text_color(rgb(if safe_http_url(url) {
                        theme.brand_bright
                    } else {
                        theme.text
                    }))
                    .child(localize_backend_text(locale, label))
                    .when(safe_http_url(url), |element| {
                        element.child(
                            div()
                                .text_size(px(9.))
                                .text_color(rgb(theme.muted))
                                .child(url.to_owned()),
                        )
                    })
                    .into_any_element()
            }
        }
        "image" if block.get("inlineEmoji").and_then(Value::as_bool) == Some(true) => div()
            .text_size(px(14.))
            .child(
                block
                    .get("alt")
                    .and_then(Value::as_str)
                    .unwrap_or(text)
                    .to_owned(),
            )
            .into_any_element(),
        "image" => super::message_image_tile::MessageImageTile {
            theme,
            locale,
            source_url: image_url(block),
            alt_text: localize_backend_text(
                locale,
                block.get("alt").and_then(Value::as_str).unwrap_or_default(),
            ),
            gallery: Vec::new(),
            is_gallery: false,
            gallery_index: 0,
        }
        .render()
        .into_any_element(),
        "quote" => {
            let sender = block
                .get("senderName")
                .and_then(Value::as_str)
                .unwrap_or("Mensagem citada");
            let time = block
                .get("time")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let preview = block
                .get("preview")
                .and_then(Value::as_str)
                .unwrap_or_default();
            div()
                .flex()
                .items_stretch()
                .gap(px(12.))
                .pr(px(12.))
                .border_1()
                .border_color(theme.color("messageQuoteBorder"))
                .rounded(px(4.))
                .bg(theme.color("messageQuoteBackground"))
                .child(
                    div()
                        .w(px(4.))
                        .flex_shrink_0()
                        .rounded(px(2.))
                        .bg(theme.color("messageQuoteAccent")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .py(px(5.))
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(rgb(theme.muted))
                                .truncate()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(if time.is_empty() {
                                    localize_backend_text(locale, sender)
                                } else {
                                    format!("{} · {}", localize_backend_text(locale, sender), time)
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .line_clamp(2)
                                .text_color(text_color)
                                .child(localize_backend_text(locale, preview)),
                        ),
                )
                .into_any_element()
        }
        "code" => CodeBlock {
            source: block
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            language: block
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or("code")
                .into(),
            theme,
            locale,
            outgoing,
        }
        .into_any_element(),
        "systemEvent" => {
            let event = block.get("event").unwrap_or(&Value::Null);
            let detail = event
                .get("detail")
                .and_then(Value::as_str)
                .or_else(|| event.get("title").and_then(Value::as_str))
                .or_else(|| event.get("kind").and_then(Value::as_str))
                .unwrap_or("Atividade da conversa");
            div()
                .w_full()
                .p(px(8.))
                .rounded(px(6.))
                .bg(rgba((theme.color_rgb("surface3") << 8) | 0xb8))
                .border_1()
                .border_color(rgb(theme.line))
                .text_size(px(12.))
                .text_color(rgb(theme.muted))
                .text_center()
                .child(localize_backend_text(locale, detail))
                .into_any_element()
        }
        _ => {
            let fallback = ["text", "code", "url", "preview", "title"]
                .iter()
                .find_map(|field| block.get(field).and_then(Value::as_str))
                .unwrap_or_default();
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(rgb(theme.text))
                .child(localize_backend_text(locale, fallback))
                .into_any_element()
        }
    }
}

fn is_video_preview(url: &str) -> bool {
    let host = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    host.eq_ignore_ascii_case("youtu.be") || host.to_ascii_lowercase().ends_with("youtube.com")
}

fn safe_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return false;
    }
    let host = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default();
    !host.contains('@') && !host.is_empty()
}

/// Validate SharePoint and OneDrive reference URLs using the Qt URL policy.
/// Other HTTP links remain valid message links, but cannot be opened as files.
fn safe_sharepoint_file_url(value: &str) -> Option<&str> {
    let candidate = value.trim();
    let rest = candidate.get(..8)?;
    if !rest.eq_ignore_ascii_case("https://") {
        return None;
    }
    let authority = candidate[8..].split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(':')
        || authority.ends_with('.')
    {
        return None;
    }
    let host = authority.to_ascii_lowercase();
    let trusted_domains = [
        "sharepoint.com",
        "sharepoint.us",
        "sharepoint.cn",
        "sharepoint.de",
        "sharepoint-mil.us",
        "sharepoint-df.com",
        "1drv.ms",
    ];
    let trusted = trusted_domains
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    trusted.then_some(candidate)
}

#[cfg(test)]
mod message_body_source_tests {
    use super::*;

    #[test]
    fn body_fallback_is_not_rendered_when_content_blocks_render() {
        assert_eq!(body_fallback_if_needed(false, "same fixture text"), None);
        assert_eq!(
            body_fallback_if_needed(true, "fallback fixture text"),
            Some("fallback fixture text")
        );
        assert_eq!(body_fallback_if_needed(true, "  "), None);
    }

    #[test]
    fn requests_authenticated_download_for_teams_web_card_image() {
        let image_url =
            "https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-wus-test/views/imgo";
        let block = serde_json::json!({
            "kind": "image",
            "source": {"kind": "teams", "url": image_url}
        });
        let request = protected_image_request(&block, "chat", "message")
            .expect("card image should use the authenticated download path");
        assert_eq!(request.source_kind, "teams");
        assert_eq!(request.source_value, image_url);

        let unrelated = serde_json::json!({
            "kind": "image",
            "source": {
                "kind": "teams",
                "url": "https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-wus-test/views/other"
            }
        });
        assert!(protected_image_request(&unrelated, "chat", "message").is_none());
    }

    #[test]
    fn requests_authenticated_download_for_teams_external_card_image_proxy() {
        let image_url = "https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url=https%3A%2F%2Fcdn.example.com%2Fcard.png&v=1";
        let block = serde_json::json!({
            "kind": "image",
            "source": {"kind": "teams", "url": image_url}
        });
        let request = protected_image_request(&block, "chat", "message")
            .expect("external card image should use authenticated media loading");

        assert_eq!(request.source_kind, "teams");
        assert_eq!(request.source_value, image_url);
    }

    #[test]
    fn rich_card_surface_detects_parsed_cards_and_card_attachments() {
        let parsed_card = serde_json::json!({
            "blocks": [{
                "kind": "card",
                "blocks": [{"kind": "text", "text": "fixture"}]
            }]
        });
        assert!(has_rich_card_payload(&parsed_card));

        let pending_card = serde_json::json!({
            "attachments": [{
                "contentType": "application/vnd.microsoft.card.adaptive"
            }]
        });
        assert!(has_rich_card_payload(&pending_card));

        let plain_message = serde_json::json!({
            "blocks": [{"kind": "text", "text": "fixture"}]
        });
        assert!(!has_rich_card_payload(&plain_message));
    }
}
