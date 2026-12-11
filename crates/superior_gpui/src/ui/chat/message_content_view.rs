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
    pub(super) fn layout_metrics(&self, window: &gpui::Window) -> (bool, f32) {
        let content = serde_json::from_str::<Value>(&self.content_json).unwrap_or(Value::Null);
        let media_only = Self::media_only(&content);
        let mut widest: f32 = 0.;
        let blocks = content
            .get("blocks")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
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
                "code" => {
                    let code = block
                        .get("code")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let font = if cfg!(target_os = "macos") {
                        "Menlo"
                    } else {
                        "monospace"
                    };
                    (measure_text(code, 12., FontWeight::NORMAL, Some(font), window) + 20.)
                        .max(320.)
                }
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
        (media_only, widest.ceil().clamp(40., 800.))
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
        let theme = self.theme;
        let locale = self.locale;
        let chat_id = chat_id.to_owned();
        let media_urls = serde_json::from_str::<Value>(message_media_json).unwrap_or(Value::Null);
        let on_open_link: Rc<dyn Fn(&mut T, String, &mut Context<T>)> = Rc::new(on_open_link);
        let on_profile_requested: Rc<dyn Fn(&mut T, String, String, &mut Context<T>)> =
            Rc::new(on_profile_requested);
        let on_quote_requested: Rc<dyn Fn(&mut T, String, &mut Context<T>)> =
            Rc::new(on_quote_requested);
        let on_open_file: Rc<dyn Fn(&mut T, String, &mut Context<T>)> = Rc::new(on_open_file);
        let on_open_preview: Rc<dyn Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>)> =
            Rc::new(on_open_preview);
        let on_retry_protected_image: Rc<
            dyn Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>),
        > = Rc::new(on_retry_protected_image);
        let mut content = serde_json::from_str::<Value>(&self.content_json).unwrap_or(Value::Null);
        let source_blocks = content
            .get_mut("blocks")
            .and_then(Value::as_array_mut)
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
                    cx,
                    on_open_link.clone(),
                    on_profile_requested.clone(),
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
                    .map(|image| resolve_image_url(image, &media_urls, &chat_id, &self.message_id))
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
                    .map(|image| protected_image_request(image, &chat_id, &self.message_id))
                    .collect();
                let protected_failed: Vec<bool> = images
                    .iter()
                    .map(|image| {
                        protected_image_failed(image, &media_urls, &chat_id, &self.message_id)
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
                        let url = resolve_image_url(image, &media_urls, &chat_id, &self.message_id);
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
                        let retry_image = on_retry_protected_image.clone();
                        let protected_request = protected_gallery[gallery_index].clone();
                        let tile = tile.render_with_protected_retry(
                            cx,
                            natural_width,
                            natural_height,
                            protected_failed[gallery_index],
                            protected_request,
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
                        let open_preview = on_open_preview.clone();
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
                    .child(render_block(block, theme, locale, self.outgoing));
                let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
                if (youtube_preview
                    || block.get("kind").and_then(Value::as_str) == Some("richPreview"))
                    && safe_http_url(url)
                {
                    let url = url.to_owned();
                    let open_link = on_open_link.clone();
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
                    let jump_to_message = on_quote_requested.clone();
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
        if let Some(body) = body_fallback_if_needed(rendered_blocks.is_empty(), &self.body) {
            rendered_blocks.push(
                div()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .child(localize_backend_text(locale, body))
                    .into_any_element(),
            );
        }
        let attachment_rows =
            attachments
                .iter()
                .enumerate()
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
                            let open_link = on_open_link.clone();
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
                            let open_preview = on_open_preview.clone();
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
                        let open_preview = on_open_preview.clone();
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
                        let open_preview = on_open_preview.clone();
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
                        let open_file = on_open_file.clone();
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
        let fallback_attachments = if attachments.is_empty() {
            self.attachment_names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let name_for_action = name.clone();
                    let open_file = on_open_file.clone();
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
                )
            });

        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(theme.color(if self.outgoing {
                "messageOutgoingText"
            } else {
                "messageIncomingText"
            }))
            .when(self.quote.is_some(), |element| {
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
            .when(self.edited, |element| {
                element.child(
                    div()
                        .text_size(px(9.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "message-edited.label", "Editada")),
                )
            })
            .when(self.outgoing, |element| element)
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
            .filter_map(|block| {
                protected_image_request(block, chat_id, &self.message_id).filter(|_| {
                    protected_image_failed(block, &media_urls, chat_id, &self.message_id)
                })
            })
            .collect()
    }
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
        || (host.ends_with(".asyncgw.teams.microsoft.com")
            && path == "/urlp/v1/url/image/Thumbnail")
        || (host == "statics.teams.cdn.office.net" && path.starts_with('/'))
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
        text.push_str(&localize_backend_text(locale, label));
        let range = start..text.len();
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
    let text = StyledText::new(text).with_highlights(highlights);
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

#[derive(gpui::IntoElement)]
struct CodeBlock {
    source: SharedString,
    language: SharedString,
    theme: Theme,
    locale: Locale,
    outgoing: bool,
}

#[derive(Default)]
struct CopyFeedback {
    generation: u64,
    visible: bool,
}

impl gpui::RenderOnce for CodeBlock {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        use crate::ui::teams::TeamTextArea;
        use std::hash::{DefaultHasher, Hash, Hasher};

        let theme = self.theme;
        let locale = self.locale;
        let family = if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "monospace"
        };
        let mut font = window.text_style().font();
        font.family = family.into();
        let font_id = window.text_system().resolve_font(&font);
        let font_size = px(12.);
        let line_height = (window.text_system().ascent(font_id, font_size)
            + window.text_system().descent(font_id, font_size))
        .ceil()
            / px(1.);
        let width = measure_text(&self.source, 12., FontWeight::NORMAL, Some(family), window)
            .ceil()
            .max(1.);
        let height =
            (self.source.bytes().filter(|byte| *byte == b'\n').count() + 1) as f32 * line_height;
        let mut key = DefaultHasher::new();
        (&self.source, &self.language).hash(&mut key);
        let outgoing = self.outgoing;
        let input = window.use_keyed_state(
            ("message-code-editor", key.finish() as usize),
            cx,
            |_, cx| {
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
                .with_text_metrics(12., line_height)
                .with_code(self.language.to_string(), outgoing, cx)
            },
        );
        input.update(cx, |field, cx| {
            field.set_theme_locale(theme, locale, cx);
            field.configure_size(width, height, cx);
        });
        let feedback = window.use_keyed_state("message-code-copy-feedback", cx, |_, _| {
            CopyFeedback::default()
        });
        let copied = feedback.read(cx).visible;
        let source = self.source;
        let input_for_copy = input.clone();
        let surface: gpui::Hsla = theme.color("surface3").into();
        div()
            .flex()
            .flex_col()
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(surface.opacity(0.9))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(self.language),
                    )
                    .child(
                        div()
                            .id("copy-message-code")
                            .size(px(26.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(fluent_icon("CopyRegular", icon_tone(theme), 15.))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    crate::ui::shared::StyledToolTip::new(theme, "Copiar código")
                                })
                                .into()
                            })
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    source.to_string(),
                                ));
                                input_for_copy.update(cx, |field, cx| field.select_range(0, 0, cx));
                                feedback.update(cx, |feedback, cx| {
                                    feedback.generation = feedback.generation.wrapping_add(1);
                                    feedback.visible = true;
                                    cx.notify();
                                    let generation = feedback.generation;
                                    cx.spawn(async move |view, cx| {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_millis(1200))
                                            .await;
                                        let _ = view.update(cx, |feedback, cx| {
                                            if feedback.generation == generation {
                                                feedback.visible = false;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .detach();
                                });
                            }),
                    ),
            )
            .child(div().h(px(1.)).bg(rgb(theme.line)))
            .child(
                div()
                    .id("message-code-horizontal-scroll")
                    .overflow_x_scroll()
                    .child(
                        div()
                            .w(px(width + 20.))
                            .pl(px(10.))
                            .pt(px(8.))
                            .pb(px(10.))
                            .child(input),
                    ),
            )
            .when(copied, |panel| {
                panel.child(
                    div()
                        .pl(px(10.))
                        .pb(px(5.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child("Copiado"),
                )
            })
    }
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

fn render_block(block: &Value, theme: Theme, locale: Locale, outgoing: bool) -> AnyElement {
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
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(text_color)
            .child(localize_backend_text(locale, text))
            .into_any_element(),
        "mention" => div()
            .text_size(px(14.))
            .line_height(px(20.))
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
        "list" => {
            let ordered = block
                .get("ordered")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let rows = block
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(index, item)| {
                    let item_blocks = item
                        .get("blocks")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let text = item_blocks
                        .iter()
                        .map(|part| {
                            part.get("text")
                                .or_else(|| part.get("url"))
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                        })
                        .collect::<String>();
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .text_size(px(14.))
                        .child(if ordered {
                            let number = item
                                .get("value")
                                .and_then(Value::as_i64)
                                .filter(|number| *number != 0)
                                .unwrap_or(index as i64 + 1);
                            format!("{number}.")
                        } else {
                            "•".to_owned()
                        })
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .text_color(text_color)
                                .child(localize_backend_text(locale, &text)),
                        )
                });
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(rows)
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
}
