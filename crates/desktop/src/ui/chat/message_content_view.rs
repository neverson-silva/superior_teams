use crate::ui::teams::{TeamTextArea, TeamTextField};
use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr, tr_static},
    theme::Theme,
};
use gpui::{
    AnyElement, Context, Entity, FontStyle, FontWeight, HighlightStyle, InteractiveElement,
    KeyDownEvent, ObjectFit, Pixels, Point, SharedString, StrikethroughStyle, StyledText,
    UnderlineStyle, div, img, prelude::*, px, rgb, rgba,
};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

type ProfileHoverAction<T> =
    Rc<dyn Fn(&mut T, String, String, bool, Point<Pixels>, &mut Context<T>)>;
type TextProfileHoverHandler = Rc<dyn Fn(String, String, bool, Point<Pixels>, &mut gpui::App)>;

/// Native renderer for the persisted MessageContent JSON used by the Qt UI.
/// It keeps unknown content forward-compatible by falling back to its text,
/// code, URL, preview, or title fields.
pub struct MessageContentView {
    pub theme: Theme,
    pub locale: Locale,
    pub body: String,
    pub message_id: String,
    pub current_user_id: String,
    pub selection_width: f32,
    pub content_json: String,
    pub outgoing: bool,
    pub attachment_names: Vec<String>,
    pub quote: Option<String>,
    pub edited: bool,
    pub format_bold_markdown: bool,
    pub card_input_values: HashMap<String, String>,
    pub card_input_fields: HashMap<String, Entity<TeamTextField>>,
    pub card_busy: HashSet<String>,
    pub card_action_notes: HashMap<String, String>,
    pub card_local_state: HashMap<String, bool>,
    pub card_choice_results: HashMap<String, Vec<crate::domain::card_interaction::CardChoice>>,
    pub card_choice_queries: HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct MessageContentLayoutMetrics {
    pub media_only: bool,
    pub standalone_card: bool,
    pub has_rich_card: bool,
    /// Unwrapped, style-aware max-content width. The chat applies the
    /// available-width constraint later, where GPUI performs soft wrapping.
    pub max_content_width: f32,
}

pub(super) struct CachedMessageContentLayout {
    pub content: Arc<Value>,
    pub metrics: MessageContentLayoutMetrics,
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
    profile_hover: ProfileHoverAction<T>,
    open_quote: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    open_file: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    open_preview: Rc<dyn Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>)>,
    retry_image: Rc<dyn Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>)>,
    card_input_change: Rc<dyn Fn(&mut T, String, String, &mut Context<T>)>,
    card_action: Rc<dyn Fn(&mut T, usize, Value, Value, &mut Context<T>)>,
    card_input_values: HashMap<String, String>,
    card_input_fields: HashMap<String, Entity<TeamTextField>>,
    card_busy: HashSet<String>,
    card_notes: HashMap<String, String>,
    card_local_state: HashMap<String, bool>,
    card_choice_results: HashMap<String, Vec<crate::domain::card_interaction::CardChoice>>,
    card_choice_queries: HashMap<String, String>,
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

    /// Cache content parsing and intrinsic text measurement for as long as this
    /// virtualized row remains mounted. The cache key tracks the message's
    /// content generation and the font environment that shapes it.
    pub(super) fn layout_metrics(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        content_layout_key: u64,
    ) -> Entity<CachedMessageContentLayout> {
        let mut key = DefaultHasher::new();
        self.message_id.hash(&mut key);
        content_layout_key.hash(&mut key);
        self.body.hash(&mut key);
        self.locale.code().hash(&mut key);
        self.format_bold_markdown.hash(&mut key);
        crate::ui::theme::conversation_font_family().hash(&mut key);
        crate::ui::theme::conversation_font_weight()
            .0
            .to_bits()
            .hash(&mut key);
        let inherited_text_style = window.text_style();
        inherited_text_style.font_family.hash(&mut key);
        inherited_text_style.font_features.hash(&mut key);
        inherited_text_style.font_fallbacks.hash(&mut key);
        inherited_text_style.font_style.hash(&mut key);
        window.scale_factor().to_bits().hash(&mut key);
        let state_key = key.finish() as usize;

        window.use_keyed_state(("message-content-layout", state_key), cx, |window, _| {
            let mut content =
                serde_json::from_str::<Value>(&self.content_json).unwrap_or(Value::Null);
            normalize_legacy_heading_weight(&mut content, &self.body);
            let content = Arc::new(content);
            let metrics = self.compute_layout_metrics(&content, window);
            CachedMessageContentLayout { content, metrics }
        })
    }

    fn compute_layout_metrics(
        &self,
        content: &Value,
        window: &gpui::Window,
    ) -> MessageContentLayoutMetrics {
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
        let measure = |text: &str| {
            measure_text(
                text,
                14.,
                crate::ui::theme::conversation_font_weight(),
                Some(crate::ui::theme::conversation_font_family()),
                window,
            )
        };
        let mut index = 0;
        while let Some(block) = blocks.get(index) {
            let rendered_text = block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let preview = block.get("preview");
            let width = match block
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
            {
                _ if is_inline_block(block) && !is_youtube_preview_block(block) => {
                    let start = index;
                    while blocks.get(index).is_some_and(|segment| {
                        is_inline_block(segment) && !is_youtube_preview_block(segment)
                    }) {
                        index += 1;
                    }
                    widest = widest.max(inline_blocks_max_content_width(
                        &blocks[start..index],
                        self.theme,
                        self.locale,
                        self.format_bold_markdown,
                        &self.current_user_id,
                        window,
                    ));
                    continue;
                }
                "quote" => {
                    let sender =
                        block
                            .get("senderName")
                            .and_then(Value::as_str)
                            .unwrap_or(tr_static(
                                self.locale,
                                "message-content.quotedMessage",
                                "Mensagem citada",
                            ));
                    let time = block
                        .get("time")
                        .and_then(Value::as_str)
                        .filter(|time| !time.is_empty());
                    let header = time.map_or_else(
                        || sender.to_owned(),
                        |time| {
                            format!(
                                "{sender} {}",
                                super::message_timeline::format_quote_time(time, self.locale)
                            )
                        },
                    );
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
                "carousel" => 340.,
                "list" => block
                    .get("items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|item| {
                        let item_blocks = item
                            .get("blocks")
                            .and_then(Value::as_array)
                            .map(Vec::as_slice)
                            .unwrap_or_default();
                        inline_blocks_max_content_width(
                            item_blocks,
                            self.theme,
                            self.locale,
                            self.format_bold_markdown,
                            &self.current_user_id,
                            window,
                        ) + 24.
                    })
                    .fold(0., f32::max),
                "richPreview" | "link" => {
                    let value = preview
                        .filter(|_| is_youtube_preview_block(block))
                        .unwrap_or(block);
                    let title = value
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(tr_static(
                            self.locale,
                            "message-content.sharedVideo",
                            "Vídeo compartilhado",
                        ));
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
        MessageContentLayoutMetrics {
            media_only,
            standalone_card,
            has_rich_card,
            max_content_width: widest.ceil().clamp(40., 800.),
        }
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
            current_user_id: String::new(),
            selection_width: 1.,
            content_json: String::new(),
            outgoing: false,
            attachment_names: Vec::new(),
            quote: None,
            edited: false,
            format_bold_markdown: false,
            card_input_values: HashMap::new(),
            card_input_fields: HashMap::new(),
            card_busy: HashSet::new(),
            card_action_notes: HashMap::new(),
            card_local_state: HashMap::new(),
            card_choice_results: HashMap::new(),
            card_choice_queries: HashMap::new(),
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
        self.render_with_card_interactions_in_cache(
            cx,
            chat_id,
            media_urls,
            image_cache,
            HashMap::new(),
            HashMap::new(),
            HashSet::new(),
            HashMap::new(),
            HashMap::new(),
            None,
            on_open_link,
            on_profile_requested,
            on_quote_requested,
            on_open_file,
            on_open_preview,
            on_retry_protected_image,
            |_, _, _, _| {},
            |_, _, _, _, _| {},
            |_, _, _, _, _, _| {},
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_with_card_interactions_in_cache<T: 'static>(
        &self,
        cx: &Context<T>,
        chat_id: &str,
        media_urls: &Value,
        image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
        card_input_values: HashMap<String, String>,
        card_input_fields: HashMap<String, Entity<TeamTextField>>,
        card_busy: HashSet<String>,
        card_action_notes: HashMap<String, String>,
        card_local_state: HashMap<String, bool>,
        parsed_content: Option<Arc<Value>>,
        on_open_link: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_profile_requested: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_quote_requested: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_file: impl Fn(&mut T, String, &mut Context<T>) + 'static,
        on_open_preview: impl Fn(&mut T, MessageAttachmentPreviewRequest, &mut Context<T>) + 'static,
        on_retry_protected_image: impl Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>)
        + 'static,
        on_card_input_change: impl Fn(&mut T, String, String, &mut Context<T>) + 'static,
        on_card_action: impl Fn(&mut T, usize, Value, Value, &mut Context<T>) + 'static,
        on_profile_hover: impl Fn(&mut T, String, String, bool, Point<Pixels>, &mut Context<T>)
        + 'static,
    ) -> AnyElement {
        let content = parsed_content.unwrap_or_else(|| {
            Arc::new(serde_json::from_str::<Value>(&self.content_json).unwrap_or(Value::Null))
        });
        let actions = MessageContentActions {
            open_link: Rc::new(on_open_link),
            open_profile: Rc::new(on_profile_requested),
            profile_hover: Rc::new(on_profile_hover),
            open_quote: Rc::new(on_quote_requested),
            open_file: Rc::new(on_open_file),
            open_preview: Rc::new(on_open_preview),
            retry_image: Rc::new(on_retry_protected_image),
            card_input_change: Rc::new(on_card_input_change),
            card_action: Rc::new(on_card_action),
            card_input_values,
            card_input_fields,
            card_busy,
            card_notes: card_action_notes,
            card_local_state,
            card_choice_results: self.card_choice_results.clone(),
            card_choice_queries: self.card_choice_queries.clone(),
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
            if block.get("kind").and_then(Value::as_str) == Some("carousel") {
                let pages = block
                    .get("pages")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|page| {
                        let page_content = serde_json::json!({"blocks": page});
                        self.render_content(
                            cx,
                            chat_id,
                            media_urls,
                            &page_content,
                            actions,
                            false,
                            true,
                        )
                    })
                    .collect();
                rendered_blocks.push(
                    MessageCarousel {
                        key: SharedString::from(format!("{}-{index}", self.message_id)),
                        theme,
                        initial_page: block
                            .get("initialPage")
                            .and_then(Value::as_u64)
                            .and_then(|page| usize::try_from(page).ok())
                            .unwrap_or_default(),
                        pages,
                    }
                    .into_any_element(),
                );
                index += 1;
                continue;
            }
            if block.get("kind").and_then(Value::as_str) == Some("card") {
                let computed_card_index = blocks
                    .iter()
                    .take(index)
                    .filter(|candidate| {
                        candidate.get("kind").and_then(Value::as_str) == Some("card")
                    })
                    .count();
                let card_index = block
                    .get("interactionIndex")
                    .and_then(Value::as_u64)
                    .and_then(|index| usize::try_from(index).ok())
                    .unwrap_or(computed_card_index);
                let heading = block
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let document = block.get("document").unwrap_or(&Value::Null);
                let cached_thumbnail = attachments.iter().any(|attachment| {
                    let thumbnail = attachment
                        .get("contentType")
                        .or_else(|| attachment.get("contenttype"))
                        .and_then(Value::as_str)
                        == Some("application/vnd.microsoft.card.thumbnail");
                    thumbnail
                        && attachment.get("content").is_some_and(|content| {
                            content == document
                                || content
                                    .as_str()
                                    .filter(|value| value.len() <= 128 * 1024)
                                    .and_then(|value| serde_json::from_str::<Value>(value).ok())
                                    .as_ref()
                                    == Some(document)
                        })
                });
                let preview_url = document
                    .get("url")
                    .and_then(Value::as_str)
                    .or_else(|| block.pointer("/actions/0/url").and_then(Value::as_str));
                if (document.get("type").and_then(Value::as_str)
                    == Some("SuperiorTeamsLinkPreview")
                    || cached_thumbnail)
                    && preview_url.is_some_and(safe_http_url)
                {
                    let url = preview_url.unwrap().to_owned();
                    let domain = url::Url::parse(&url)
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_owned))
                        .unwrap_or_default();
                    let preview_image = block
                        .get("blocks")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .find(|block| block.get("kind").and_then(Value::as_str) == Some("image"));
                    let preview_text = document
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let open = actions.open_link.clone();
                    rendered_blocks.push(
                        div()
                            .id(("message-link-preview", index))
                            .w_full()
                            .max_w(px(462.))
                            .min_w(px(0.))
                            .flex()
                            .rounded(px(4.))
                            .overflow_hidden()
                            .bg(theme.color("surface1"))
                            .cursor_pointer()
                            .when_some(preview_image, |card, image| {
                                let source =
                                    resolve_image_url(image, media_urls, chat_id, &self.message_id);
                                card.child(
                                    gpui::img(source)
                                        .w(px(120.))
                                        .h(px(96.))
                                        .flex_none()
                                        .object_fit(gpui::ObjectFit::Cover)
                                        .when_some(actions.image_cache.as_ref(), |image, cache| {
                                            image.image_cache(cache)
                                        })
                                        .with_fallback(|| {
                                            div().w(px(120.)).h(px(96.)).into_any_element()
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .h(px(96.))
                                    .p(px(12.))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .line_height(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(heading.to_owned()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(16.))
                                            .line_clamp(2)
                                            .child(preview_text.to_owned()),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.muted))
                                            .child(domain),
                                    ),
                            )
                            .cursor_pointer()
                            .on_click(
                                cx.listener(move |this, _, _, cx| open(this, url.clone(), cx)),
                            )
                            .into_any_element(),
                    );
                    index += 1;
                    continue;
                }
                let visibility_prefix = format!("{card_index}:visibility:");
                let mut display_block = block.clone();
                if actions
                    .card_local_state
                    .keys()
                    .any(|key| key.starts_with(&visibility_prefix))
                {
                    display_block["blocks"] = Value::Array(super::adaptive_card_display_blocks(
                        document,
                        card_index,
                        &actions.card_local_state,
                    ));
                }
                let body = self.render_content(
                    cx,
                    chat_id,
                    media_urls,
                    &display_block,
                    actions,
                    false,
                    true,
                );
                let input_views =
                    render_card_inputs(cx, document, card_index, theme, locale, actions);
                let mut card_actions = collect_card_actions(document);
                if card_actions.is_empty() {
                    card_actions = block
                        .get("actions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|action| {
                            serde_json::json!({
                                "type": "Action.OpenUrl",
                                "title": action.get("label").cloned().unwrap_or(Value::Null),
                                "url": action.get("url").cloned().unwrap_or(Value::Null),
                            })
                        })
                        .collect();
                }
                let busy_key = card_index.to_string();
                let busy = actions.card_busy.contains(&busy_key);
                let buttons = card_actions
                    .iter()
                    .enumerate()
                    .filter_map(|(action_index, action)| {
                        let kind = action
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let title = action
                            .get("title")
                            .and_then(Value::as_str)
                            .or_else(|| action.get("name").and_then(Value::as_str))
                            .filter(|title| !title.trim().is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| match kind {
                                "Action.OpenUrl" | "Action.OpenURL" | "OpenUri" | "openUrl" => {
                                    tr(locale, "message-content.cardOpenLink", "Abrir link")
                                        .to_string()
                                }
                                "Action.Submit" => {
                                    tr(locale, "message-content.cardSubmit", "Enviar").to_string()
                                }
                                "Action.Execute" => {
                                    tr(locale, "message-content.cardExecute", "Executar")
                                        .to_string()
                                }
                                "Action.ShowCard" => {
                                    tr(locale, "message-content.cardShow", "Mostrar detalhes")
                                        .to_string()
                                }
                                "Action.ToggleVisibility" => {
                                    tr(locale, "message-content.cardToggle", "Alternar detalhes")
                                        .to_string()
                                }
                                _ => String::new(),
                            });
                        if title.is_empty() {
                            return None;
                        }
                        let url = match kind {
                            "Action.OpenUrl" | "Action.OpenURL" => {
                                action.get("url").and_then(Value::as_str)
                            }
                            "openUrl" => action.get("value").and_then(Value::as_str),
                            "OpenUri" => action
                                .get("targets")
                                .and_then(Value::as_array)
                                .and_then(|targets| {
                                    targets.iter().find(|target| {
                                        target.get("os").and_then(Value::as_str) == Some("default")
                                    })
                                })
                                .and_then(|target| target.get("uri"))
                                .and_then(Value::as_str),
                            "Action.Submit" => special_submit_url(action),
                            _ => None,
                        };
                        let can_open = url.is_some_and(safe_http_url);
                        let unavailable =
                            kind == "Action.Submit" && submit_action_is_unavailable(action);
                        let can_invoke = matches!(kind, "Action.Submit" | "Action.Execute")
                            && !can_open
                            && !unavailable;
                        let local_action =
                            matches!(kind, "Action.ShowCard" | "Action.ToggleVisibility");
                        if !can_open && !can_invoke && !local_action && !unavailable {
                            return None;
                        }
                        let open_url = url.map(str::to_owned);
                        let label = title;
                        let mut raw_action = action.clone();
                        if kind == "Action.ShowCard" {
                            raw_action["__superiorActionIndex"] = Value::from(action_index);
                        }
                        if kind == "Action.ToggleVisibility" {
                            let mut target_values = serde_json::Map::new();
                            for target in action
                                .get("targetElements")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                            {
                                let Some(element_id) = target
                                    .get("elementId")
                                    .and_then(Value::as_str)
                                    .or_else(|| target.as_str())
                                else {
                                    continue;
                                };
                                let state_key = format!("{card_index}:visibility:{element_id}");
                                let visible = actions
                                    .card_local_state
                                    .get(&state_key)
                                    .copied()
                                    .unwrap_or_else(|| {
                                        card_element_visibility(document, element_id)
                                            .unwrap_or(true)
                                    });
                                let next = target
                                    .get("isVisible")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(!visible);
                                target_values.insert(element_id.to_owned(), Value::Bool(next));
                            }
                            raw_action["__superiorTargetVisibility"] = Value::Object(target_values);
                        }
                        let input_values = card_input_values(document, card_index, actions);
                        let open_link = actions.open_link.clone();
                        let open_link_keyboard = open_link.clone();
                        let invoke = actions.card_action.clone();
                        let invoke_keyboard = invoke.clone();
                        let key_action = raw_action.clone();
                        let key_inputs = input_values.clone();
                        let keyboard_url = open_url.clone();
                        let click_action = raw_action.clone();
                        let click_inputs = input_values.clone();
                        let mut button = div()
                            .id(("message-card-action", action_index))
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
                            .text_color(rgb(if unavailable {
                                theme.muted
                            } else {
                                theme.rich_card_action_text_rgb()
                            }))
                            .when(!busy, |button| {
                                button.cursor_pointer().hover(|button| {
                                    button.bg(rgb(theme.rich_card_action_hover_background_rgb()))
                                })
                            })
                            .child(styled_markdown_text(locale, &label, true));
                        if can_open {
                            button = button
                                .focusable()
                                .child(fluent_icon("OpenRegular", icon_tone(theme), 13.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(url) = open_url.clone() {
                                        open_link_keyboard(this, url, cx);
                                    }
                                }))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _, cx| {
                                        if matches!(
                                            event.keystroke.key.as_str(),
                                            "enter" | "return" | "space"
                                        ) {
                                            if let Some(url) = keyboard_url.clone() {
                                                cx.stop_propagation();
                                                open_link(this, url, cx);
                                            }
                                        }
                                    },
                                ));
                        } else if can_invoke || local_action {
                            button = button
                                .when(!busy, |button| button.focusable())
                                .when(!busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        invoke(
                                            this,
                                            card_index,
                                            click_action.clone(),
                                            click_inputs.clone(),
                                            cx,
                                        );
                                    }))
                                })
                                .when(!busy, |button| {
                                    button.on_key_down(cx.listener(
                                        move |this, event: &KeyDownEvent, _, cx| {
                                            if matches!(
                                                event.keystroke.key.as_str(),
                                                "enter" | "return" | "space"
                                            ) {
                                                cx.stop_propagation();
                                                invoke_keyboard(
                                                    this,
                                                    card_index,
                                                    key_action.clone(),
                                                    key_inputs.clone(),
                                                    cx,
                                                );
                                            }
                                        },
                                    ))
                                });
                        }
                        Some(button.into_any_element())
                    })
                    .collect::<Vec<_>>();
                let expanded_show_cards = card_actions
                    .iter()
                    .enumerate()
                    .filter(|(action_index, action)| {
                        action.get("type").and_then(Value::as_str) == Some("Action.ShowCard")
                            && actions
                                .card_local_state
                                .get(&format!("{card_index}:show:{action_index}"))
                                .copied()
                                .unwrap_or(false)
                    })
                    .filter_map(|(_, action)| action.get("card"))
                    .map(|card| {
                        let blocks = super::adaptive_card_display_blocks(
                            card,
                            card_index,
                            &actions.card_local_state,
                        );
                        let nested_card = serde_json::json!({
                            "kind": "card",
                            "interactionIndex": card_index,
                            "document": card,
                            "blocks": blocks,
                        });
                        self.render_content(
                            cx,
                            chat_id,
                            media_urls,
                            &serde_json::json!({"blocks": [nested_card]}),
                            actions,
                            false,
                            true,
                        )
                    })
                    .collect::<Vec<_>>();
                let has_body = display_block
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
                        .children(input_views)
                        .children(expanded_show_cards)
                        .when(!buttons.is_empty(), |card| {
                            card.child(div().flex().flex_wrap().gap(px(6.)).children(buttons))
                        })
                        .when(busy, |card| {
                            card.child(div().text_size(px(12.)).text_color(rgb(theme.muted)).child(
                                tr(
                                    locale,
                                    "message-content.cardSubmitting",
                                    "Enviando resposta…",
                                ),
                            ))
                        })
                        .when_some(actions.card_notes.get(&busy_key), |card, note| {
                            card.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(localize_backend_text(locale, note)),
                            )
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
            if block.get("kind").and_then(Value::as_str) == Some("table") {
                let rows = block
                    .get("rows")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .map(|(row_index, row)| {
                        let cells = row
                            .as_array()
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .map(|(cell_index, cell)| {
                                let content = serde_json::json!({"blocks": cell});
                                div()
                                    .id(("message-table-cell", row_index * 16 + cell_index))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .p(px(7.))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .child(self.render_content(
                                        cx, chat_id, media_urls, &content, actions, false,
                                        card_body,
                                    ))
                            })
                            .collect::<Vec<_>>();
                        div()
                            .id(("message-table-row", row_index))
                            .flex()
                            .w_full()
                            .children(cells)
                    })
                    .collect::<Vec<_>>();
                rendered_blocks.push(
                    div()
                        .id(("message-table", index))
                        .flex()
                        .flex_col()
                        .w_full()
                        .children(rows)
                        .into_any_element(),
                );
                index += 1;
                continue;
            }
            if block.get("kind").and_then(Value::as_str) == Some("chart") {
                let title = block
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let points = block
                    .get("points")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let scale = points
                    .iter()
                    .filter_map(|point| point.get("value").and_then(Value::as_f64))
                    .map(f64::abs)
                    .fold(0.0_f64, f64::max)
                    .max(1.0);
                let rows = points.iter().enumerate().map(|(point_index, point)| {
                    let label = point
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let series = point
                        .get("series")
                        .and_then(Value::as_str)
                        .filter(|series| !series.is_empty());
                    let value = point
                        .get("value")
                        .and_then(Value::as_f64)
                        .unwrap_or_default();
                    let value_text = value.to_string();
                    let point_label = series
                        .map_or_else(|| label.to_owned(), |series| format!("{series} · {label}"));
                    let bar_width = ((value.abs() / scale) * 150.0).clamp(2.0, 150.0) as f32;
                    let bar_color = point
                        .get("color")
                        .and_then(Value::as_str)
                        .and_then(parse_markup_color)
                        .unwrap_or_else(|| theme.color_rgb("messageChartDefaultSeries"));
                    let tooltip_text = format!("{point_label}: {value_text}");
                    div()
                        .id(("message-chart-point", index * 64 + point_index))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(112.))
                                .flex_none()
                                .truncate()
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted))
                                .child(point_label),
                        )
                        .child(
                            div()
                                .id(("message-chart-bar-tooltip", index * 64 + point_index))
                                .flex_1()
                                .min_w(px(24.))
                                .h(px(12.))
                                .rounded(px(3.))
                                .bg(rgb(theme.color_rgb("surface2")))
                                .child(
                                    div()
                                        .w(px(bar_width))
                                        .h_full()
                                        .rounded(px(3.))
                                        .bg(rgb(bar_color)),
                                )
                                .tooltip(move |_, cx| {
                                    let label = tooltip_text.clone();
                                    cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, label))
                                        .into()
                                }),
                        )
                        .child(
                            div()
                                .w(px(54.))
                                .flex_none()
                                .text_size(px(10.))
                                .text_color(rgb(theme.text))
                                .text_right()
                                .child(value_text),
                        )
                });
                let mut chart = div()
                    .id(("message-chart", index))
                    .w_full()
                    .max_w(px(440.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(10.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.color_rgb("surface1")));
                if !title.is_empty() {
                    chart = chart.child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(title.to_owned()),
                    );
                }
                chart = chart.children(rows);
                rendered_blocks.push(chart.into_any_element());
                index += 1;
                continue;
            }
            if block.get("kind").and_then(Value::as_str) == Some("blockQuote") {
                let body =
                    self.render_content(cx, chat_id, media_urls, block, actions, false, card_body);
                rendered_blocks.push(
                    div()
                        .id(("message-blockquote", index))
                        .flex()
                        .items_stretch()
                        .gap(px(10.))
                        .pl(px(10.))
                        .border_l_2()
                        .border_color(rgb(theme.line))
                        .text_color(rgb(theme.muted))
                        .child(body)
                        .into_any_element(),
                );
                index += 1;
                continue;
            }
            if block.get("kind").and_then(Value::as_str) == Some("horizontalRule") {
                rendered_blocks.push(
                    div()
                        .id(("message-horizontal-rule", index))
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(rgb(theme.line))
                        .into_any_element(),
                );
                index += 1;
                continue;
            }
            let youtube_preview = is_youtube_preview_block(block);
            if is_inline_block(block) && !youtube_preview {
                let start = index;
                while index < blocks.len()
                    && is_inline_block(&blocks[index])
                    && !is_youtube_preview_block(&blocks[index])
                {
                    index += 1;
                }
                rendered_blocks.push(render_inline_segments(
                    &blocks[start..index],
                    theme,
                    locale,
                    self.outgoing,
                    card_body || self.format_bold_markdown,
                    &self.current_user_id,
                    self.selection_width,
                    cx,
                    actions.open_link.clone(),
                    actions.open_profile.clone(),
                    actions.profile_hover.clone(),
                    &self.message_id,
                    start,
                    chat_id,
                    media_urls,
                    actions.image_cache.clone(),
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
                    .child(render_block(
                        block,
                        theme,
                        locale,
                        self.outgoing,
                        &self.current_user_id,
                        card_body,
                    ));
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
                    .unwrap_or(tr_static(
                        locale,
                        "message-content.sharedFile",
                        "Arquivo compartilhado",
                    ));
                let content_type = attachment
                    .get("contentType")
                    .or_else(|| attachment.get("contenttype"))
                    .or_else(|| attachment.get("mimeType"))
                    .and_then(Value::as_str)
                    .unwrap_or(tr_static(
                        locale,
                        "message-content.sharedFile",
                        "Arquivo compartilhado",
                    ));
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
                    &self.current_user_id,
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
                    || is_inline_emoji_image(block)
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
                    || is_inline_emoji_image(block)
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
        || crate::infrastructure::remote::message_content::is_custom_emoji_image_url(raw_url)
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

fn card_element_visibility(document: &Value, element_id: &str) -> Option<bool> {
    fn visit(node: &Value, element_id: &str, depth: usize, remaining: &mut usize) -> Option<bool> {
        if depth > 12 || *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        match node {
            Value::Array(items) => items
                .iter()
                .find_map(|item| visit(item, element_id, depth + 1, remaining)),
            Value::Object(fields) => {
                if fields.get("id").and_then(Value::as_str) == Some(element_id) {
                    return Some(fields.get("isVisible").and_then(Value::as_bool) != Some(false));
                }
                fields
                    .iter()
                    .filter(|(key, _)| {
                        matches!(key.as_str(), "body" | "items" | "columns" | "card")
                    })
                    .find_map(|(_, value)| visit(value, element_id, depth + 1, remaining))
            }
            _ => None,
        }
    }

    visit(document, element_id, 0, &mut 128)
}

fn special_submit_url(action: &Value) -> Option<&str> {
    let data = action.get("data")?;
    let teams = data.get("msteams")?;
    let settings_type = teams
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if settings_type.eq_ignore_ascii_case("signin") {
        return teams.get("value").and_then(Value::as_str);
    }
    let invoke = teams.get("value")?;
    if invoke.get("type").and_then(Value::as_str) != Some("tab/tabInfoAction") {
        return None;
    }
    let tab = invoke.get("tabInfo")?;
    tab.get("websiteUrl")
        .and_then(Value::as_str)
        .filter(|url| safe_http_url(url))
        .or_else(|| {
            tab.get("contentUrl")
                .and_then(Value::as_str)
                .filter(|url| safe_http_url(url))
        })
}

fn submit_action_is_unavailable(action: &Value) -> bool {
    let Some(data) = action.get("data") else {
        return false;
    };
    let teams = data.get("msteams").unwrap_or(&Value::Null);
    let settings_type = teams
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let invoke_type = teams
        .get("value")
        .and_then(|value| value.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    [settings_type, invoke_type].iter().any(|value| {
        value.eq_ignore_ascii_case("appInstallToConversation")
            || value.eq_ignore_ascii_case("addAppToConversation")
    })
}

fn collect_card_inputs(document: &Value, include_show_cards: bool) -> Vec<Value> {
    fn visit(
        node: &Value,
        depth: usize,
        remaining: &mut usize,
        include_show_cards: bool,
        output: &mut Vec<Value>,
    ) {
        if depth > 12 || *remaining == 0 || output.len() >= 100 {
            return;
        }
        if node.get("isVisible").and_then(Value::as_bool) == Some(false) {
            return;
        }
        *remaining -= 1;
        match node {
            Value::Array(items) => {
                for item in items {
                    visit(item, depth + 1, remaining, include_show_cards, output);
                }
            }
            Value::Object(fields) => {
                if fields.get("isVisible").and_then(Value::as_bool) == Some(false) {
                    return;
                }
                if fields
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.starts_with("Input."))
                    && fields.get("id").and_then(Value::as_str).is_some()
                {
                    output.push(node.clone());
                }
                for (key, value) in fields {
                    if matches!(key.as_str(), "body" | "items" | "columns" | "inlines")
                        || (include_show_cards && key == "card")
                    {
                        visit(value, depth + 1, remaining, include_show_cards, output);
                    }
                }
            }
            _ => {}
        }
    }

    let mut output = Vec::new();
    visit(document, 0, &mut 128, include_show_cards, &mut output);
    output
}

pub(super) fn card_input_descriptors(content_json: &str) -> Vec<(usize, Value)> {
    let Ok(content) = serde_json::from_str::<Value>(content_json) else {
        return Vec::new();
    };
    let mut card_index = 0;
    let mut output = Vec::new();
    for block in content
        .get("blocks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if block.get("kind").and_then(Value::as_str) != Some("card") {
            continue;
        }
        if let Some(document) = block.get("document") {
            output.extend(
                collect_card_inputs(document, true)
                    .into_iter()
                    .map(|input| (card_index, input)),
            );
        }
        card_index += 1;
    }
    output
}

fn collect_card_actions(document: &Value) -> Vec<Value> {
    fn visit(node: &Value, depth: usize, remaining: &mut usize, output: &mut Vec<Value>) {
        if depth > 12 || *remaining == 0 || output.len() >= 12 {
            return;
        }
        *remaining -= 1;
        match node {
            Value::Array(items) => {
                for item in items {
                    visit(item, depth + 1, remaining, output);
                }
            }
            Value::Object(fields) => {
                if fields.get("isVisible").and_then(Value::as_bool) == Some(false) {
                    return;
                }
                if let Some(kind) = fields.get("type").and_then(Value::as_str) {
                    if kind.starts_with("Action.")
                        && kind != "ActionSet"
                        && fields.get("isEnabled").and_then(Value::as_bool) != Some(false)
                    {
                        if !output.iter().any(|known| known == node) {
                            output.push(node.clone());
                        }
                    }
                }
                for (key, value) in fields {
                    if matches!(
                        key.as_str(),
                        "actions" | "selectAction" | "inlineAction" | "body" | "items" | "columns"
                    ) {
                        visit(value, depth + 1, remaining, output);
                    }
                }
            }
            _ => {}
        }
    }

    let mut output = Vec::new();
    visit(document, 0, &mut 128, &mut output);
    output
}

fn card_input_values<T: 'static>(
    document: &Value,
    card_index: usize,
    actions: &MessageContentActions<T>,
) -> Value {
    let mut values = serde_json::Map::new();
    for input in collect_card_inputs(document, false) {
        let Some(id) = input.get("id").and_then(Value::as_str) else {
            continue;
        };
        let key = format!("{card_index}:{id}");
        let value = actions
            .card_input_values
            .get(&key)
            .cloned()
            .or_else(|| match input.get("value") {
                Some(Value::String(value)) => Some(value.clone()),
                Some(Value::Number(value)) => Some(value.to_string()),
                Some(Value::Bool(value)) => Some(value.to_string()),
                _ => None,
            })
            .unwrap_or_default();
        values.insert(id.to_owned(), Value::String(value));
    }
    Value::Object(values)
}

fn render_card_inputs<T: 'static>(
    cx: &Context<T>,
    document: &Value,
    card_index: usize,
    theme: Theme,
    locale: Locale,
    actions: &MessageContentActions<T>,
) -> Vec<AnyElement> {
    let mut rendered = Vec::new();
    for input in collect_card_inputs(document, false) {
        let kind = input
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(id) = input.get("id").and_then(Value::as_str) else {
            continue;
        };
        let key = format!("{card_index}:{id}");
        let label = input
            .get("label")
            .or_else(|| input.get("title"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let current = actions
            .card_input_values
            .get(&key)
            .cloned()
            .or_else(|| match input.get("value") {
                Some(Value::String(value)) => Some(value.clone()),
                Some(Value::Number(value)) => Some(value.to_string()),
                Some(Value::Bool(value)) => Some(value.to_string()),
                _ => None,
            })
            .unwrap_or_default();
        match kind {
            "Input.Text" | "Input.Number" | "Input.Date" | "Input.Time" => {
                let Some(field) = actions.card_input_fields.get(&key) else {
                    continue;
                };
                let mut field_view = div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .when(!label.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(theme.muted))
                                .child(label.clone()),
                        )
                    })
                    .child(field.clone());
                if input.get("isRequired").and_then(Value::as_bool) == Some(true) {
                    field_view = field_view.child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.danger))
                            .child(tr(locale, "message-content.cardRequired", "Obrigatório")),
                    );
                }
                rendered.push(field_view.into_any_element());
            }
            "Input.ChoiceSet" => {
                let multiple = input.get("isMultiSelect").and_then(Value::as_bool) == Some(true);
                let remote_search = input
                    .get("choices.data")
                    .and_then(|data| data.get("type"))
                    .and_then(Value::as_str)
                    == Some("Data.Query");
                let searchable =
                    remote_search || input.get("style").and_then(Value::as_str) == Some("filtered");
                let query = actions
                    .card_choice_queries
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let static_choices = input
                    .get("choices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .take(32)
                    .filter_map(|choice| {
                        Some((
                            choice.get("title")?.as_str()?.to_owned(),
                            choice.get("value")?.as_str()?.to_owned(),
                        ))
                    })
                    .collect::<Vec<_>>();
                let choices = if remote_search {
                    actions
                        .card_choice_results
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .map(|choice| (choice.title.clone(), choice.value.clone()))
                        .collect::<Vec<_>>()
                } else {
                    static_choices
                        .into_iter()
                        .filter(|(title, value)| {
                            !searchable
                                || query.is_empty()
                                || title.to_lowercase().contains(&query.to_lowercase())
                                || value.to_lowercase().contains(&query.to_lowercase())
                        })
                        .collect::<Vec<_>>()
                };
                let options = choices
                    .into_iter()
                    .enumerate()
                    .map(|(index, (title, value))| {
                        let selected = if multiple {
                            current.split(',').any(|item| item == value)
                        } else {
                            current == value
                        };
                        let updated = if multiple {
                            let mut selected_values = current
                                .split(',')
                                .filter(|item| !item.is_empty())
                                .map(str::to_owned)
                                .collect::<Vec<_>>();
                            if let Some(existing) =
                                selected_values.iter().position(|item| item == &value)
                            {
                                selected_values.remove(existing);
                            } else {
                                selected_values.push(value.clone());
                            }
                            selected_values.join(",")
                        } else {
                            value.clone()
                        };
                        let change = actions.card_input_change.clone();
                        let update_key = key.clone();
                        div()
                            .id(("message-card-choice", index))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(9.))
                            .py(px(6.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(if selected { theme.brand } else { theme.line }))
                            .bg(rgb(if selected {
                                theme.surface2
                            } else {
                                theme.background
                            }))
                            .text_size(px(13.))
                            .text_color(rgb(theme.text))
                            .cursor_pointer()
                            .child(if selected { "●" } else { "○" })
                            .child(title)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                (change)(this, update_key.clone(), updated.clone(), cx);
                            }))
                            .into_any_element()
                    });
                let mut group = div().flex().flex_col().gap(px(6.));
                if !label.is_empty() {
                    group = group.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(label),
                    );
                }
                if searchable
                    && let Some(field) = actions
                        .card_input_fields
                        .get(&format!("{card_index}:query:{id}"))
                {
                    group = group.child(field.clone());
                }
                rendered.push(
                    group
                        .child(div().flex().flex_wrap().gap(px(5.)).children(options))
                        .into_any_element(),
                );
            }
            "Input.Toggle" => {
                let value_on = input
                    .get("valueOn")
                    .and_then(Value::as_str)
                    .unwrap_or("true");
                let value_off = input
                    .get("valueOff")
                    .and_then(Value::as_str)
                    .unwrap_or("false");
                let selected = current == value_on;
                let next = if selected { value_off } else { value_on }.to_owned();
                let change = actions.card_input_change.clone();
                let update_key = key.clone();
                rendered.push(
                    div()
                        .id("message-card-toggle")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(rgb(theme.text))
                        .child(if selected { "☑" } else { "☐" })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            (change)(this, update_key.clone(), next.clone(), cx);
                        }))
                        .into_any_element(),
                );
            }
            "Input.Rating" => {
                let maximum = input
                    .get("maxValue")
                    .and_then(Value::as_u64)
                    .unwrap_or(5)
                    .clamp(1, 10) as usize;
                let selected = current.parse::<usize>().unwrap_or(0);
                let stars = (1..=maximum).map(|rating| {
                    let change = actions.card_input_change.clone();
                    let update_key = key.clone();
                    div()
                        .id(("message-card-rating", rating))
                        .px(px(3.))
                        .text_size(px(20.))
                        .text_color(rgb(theme.warning))
                        .cursor_pointer()
                        .child(if rating <= selected { "★" } else { "☆" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            (change)(this, update_key.clone(), rating.to_string(), cx);
                        }))
                        .into_any_element()
                });
                rendered.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(!label.is_empty(), |row| row.child(label))
                        .children(stars)
                        .into_any_element(),
                );
            }
            _ => {}
        }
    }
    rendered
}

fn is_inline_block(block: &Value) -> bool {
    matches!(
        block.get("kind").and_then(Value::as_str),
        Some("text" | "styledText" | "inlineCode" | "link" | "mention")
    ) || is_inline_emoji_image(block)
}

fn inline_block_label(block: &Value) -> &str {
    block
        .get("text")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .or_else(|| block.get("code").and_then(Value::as_str))
        .or_else(|| block.get("url").and_then(Value::as_str))
        .unwrap_or_default()
}

fn localized_inline_block_text(
    locale: Locale,
    block: &Value,
    strong_markdown: bool,
) -> (String, Vec<Range<usize>>) {
    let is_inline_code = block.get("kind").and_then(Value::as_str) == Some("inlineCode");
    let localized = if is_inline_code {
        inline_block_label(block).to_owned()
    } else {
        localize_backend_text(locale, inline_block_label(block))
    };
    if strong_markdown && !is_inline_code {
        strip_markdown_bold(&localized)
    } else {
        (localized, Vec::new())
    }
}

fn is_inline_emoji_image(block: &Value) -> bool {
    block.get("kind").and_then(Value::as_str) == Some("image")
        && block.get("inlineEmoji").and_then(Value::as_bool) == Some(true)
}

fn is_youtube_preview_block(block: &Value) -> bool {
    block.get("kind").and_then(Value::as_str) == Some("link")
        && block.get("preview").is_some()
        && block
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(is_video_preview)
}

fn needs_individual_inline_flow(blocks: &[Value]) -> bool {
    blocks.iter().any(|block| {
        is_inline_emoji_image(block)
            || block.get("kind").and_then(Value::as_str) == Some("styledText")
                && (block
                    .get("style")
                    .and_then(|style| style.get("fontSize"))
                    .and_then(Value::as_u64)
                    .is_some()
                    || block
                        .get("style")
                        .and_then(|style| style.get("baseline"))
                        .and_then(Value::as_str)
                        .is_some()
                    || block
                        .get("style")
                        .and_then(|style| style.get("headingLevel"))
                        .and_then(Value::as_u64)
                        .is_some())
    })
}

fn inline_flow_font_size(style: &Value) -> f32 {
    let heading_level = style
        .get("headingLevel")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let baseline = style.get("baseline").and_then(Value::as_str);
    let base_font_size = if baseline.is_some() {
        12
    } else {
        match heading_level {
            1 => 24,
            2 => 21,
            3 => 18,
            4 => 16,
            5 => 15,
            6 => 14,
            _ => 14,
        }
    };
    style
        .get("fontSize")
        .and_then(Value::as_u64)
        .map(|size| size.clamp(9, 48) as f32)
        .unwrap_or(base_font_size as f32)
}

fn inline_block_highlights(
    theme: Theme,
    text_len: usize,
    strong_ranges: Vec<Range<usize>>,
    kind: &str,
    url: &str,
    style: &Value,
    mention_is_current_or_collective: bool,
    apply_markup_style: bool,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if text_len == 0 {
        return Vec::new();
    }

    let mut highlights = strong_ranges
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();

    if apply_markup_style {
        let mut highlight =
            HighlightStyle {
                font_weight: if style.get("bold").and_then(Value::as_bool) == Some(true) {
                    Some(FontWeight::BOLD)
                } else {
                    style
                        .get("headingLevel")
                        .and_then(Value::as_u64)
                        .filter(|level| (1..=6).contains(level))
                        .map(|_| FontWeight::NORMAL)
                },
                font_style: (style.get("italic").and_then(Value::as_bool) == Some(true))
                    .then_some(FontStyle::Italic),
                underline: (style.get("underline").and_then(Value::as_bool) == Some(true))
                    .then_some(UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    }),
                strikethrough: (style.get("strike").and_then(Value::as_bool) == Some(true))
                    .then_some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                ..Default::default()
            };
        if let Some(color) = style
            .get("color")
            .and_then(Value::as_str)
            .and_then(parse_markup_color)
        {
            highlight.color = Some(rgb(color).into());
        }
        if let Some(color) = style
            .get("backgroundColor")
            .and_then(Value::as_str)
            .and_then(parse_markup_color)
        {
            highlight.background_color = Some(rgb(color).into());
        }
        if !highlight_is_plain(&highlight) {
            highlights.push((0..text_len, highlight));
        }
    }

    match kind {
        "mention" => highlights.push((
            0..text_len,
            HighlightStyle {
                color: Some(
                    rgb(if mention_is_current_or_collective {
                        theme.color_rgb("messageInlineMention")
                    } else {
                        theme.color_rgb("messageInlinePersonMention")
                    })
                    .into(),
                ),
                font_weight: Some(if mention_is_current_or_collective {
                    FontWeight::SEMIBOLD
                } else {
                    crate::ui::theme::conversation_font_weight()
                }),
                ..Default::default()
            },
        )),
        "link" if safe_http_url(url) => highlights.push((
            0..text_len,
            HighlightStyle {
                color: Some(rgb(theme.color_rgb("messageInlineLink")).into()),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            },
        )),
        _ => {}
    }

    highlights
}

fn mention_is_current_or_collective(block: &Value, current_user_id: &str) -> bool {
    let label = inline_block_label(block).trim();
    let display_name = label.strip_prefix('@').unwrap_or(label);
    let collective = ["everyone", "todos", "all", "team"]
        .iter()
        .any(|name| display_name.eq_ignore_ascii_case(name))
        || ["mentionType", "type"].iter().any(|field| {
            block
                .get(*field)
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.eq_ignore_ascii_case("everyone"))
        });
    let current_user = block
        .get("userId")
        .or_else(|| block.get("user_id"))
        .and_then(Value::as_str);
    collective
        || current_user
            .is_some_and(|user_id| crate::domain::message::same_user(user_id, current_user_id))
}

/// Old local rows stored an HTML heading's default weight as an explicit bold
/// flag. Reparse only those rare rows so explicit `<strong>` inside a heading
/// is preserved while the heading itself uses the regular face.
fn normalize_legacy_heading_weight(content: &mut Value, body: &str) {
    let Some(blocks) = content.get("blocks").filter(|value| value.is_array()) else {
        return;
    };
    if !body_has_html_heading(body) || !contains_bold_heading_style(blocks) {
        return;
    }

    let attachments = content
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mentions = content
        .get("mentions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let reparsed = crate::infrastructure::remote::message_content::parse_message_content(
        body,
        attachments,
        mentions,
    );
    let Ok(reparsed_blocks) = serde_json::to_value(reparsed.blocks) else {
        return;
    };

    let mut old_comparison = blocks.clone();
    let mut new_comparison = reparsed_blocks.clone();
    remove_heading_bold_for_comparison(&mut old_comparison);
    remove_heading_bold_for_comparison(&mut new_comparison);
    if old_comparison == new_comparison {
        content["blocks"] = reparsed_blocks;
    }
}

fn body_has_html_heading(body: &str) -> bool {
    body.as_bytes().windows(3).any(|window| {
        window[0] == b'<'
            && window[1].eq_ignore_ascii_case(&b'h')
            && matches!(window[2], b'1'..=b'6')
    })
}

fn contains_bold_heading_style(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(contains_bold_heading_style),
        Value::Object(object) => {
            let is_legacy_heading =
                object
                    .get("style")
                    .and_then(Value::as_object)
                    .is_some_and(|style| {
                        style.get("bold").and_then(Value::as_bool) == Some(true)
                            && style.get("headingLevel").and_then(Value::as_u64).is_some()
                    });
            is_legacy_heading || object.values().any(contains_bold_heading_style)
        }
        _ => false,
    }
}

fn remove_heading_bold_for_comparison(value: &mut Value) {
    match value {
        Value::Array(values) => values
            .iter_mut()
            .for_each(remove_heading_bold_for_comparison),
        Value::Object(object) => {
            if let Some(Value::Object(style)) = object.get_mut("style")
                && style.get("headingLevel").and_then(Value::as_u64).is_some()
            {
                style.remove("bold");
            }
            object
                .values_mut()
                .for_each(remove_heading_bold_for_comparison);
        }
        _ => {}
    }
}

fn inline_blocks_max_content_width(
    blocks: &[Value],
    theme: Theme,
    locale: Locale,
    strong_markdown: bool,
    current_user_id: &str,
    window: &gpui::Window,
) -> f32 {
    if needs_individual_inline_flow(blocks) {
        let mut widest = 0.0_f32;
        let mut current_line_width = 0.0_f32;
        for block in blocks {
            if is_inline_emoji_image(block) {
                append_wrapped_inline_widths(&mut widest, &mut current_line_width, &[18.]);
                continue;
            }

            let kind = block
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
            let (text, strong_ranges) = localized_inline_block_text(locale, block, strong_markdown);
            let style = block.get("style").unwrap_or(&Value::Null);
            let highlights = inline_block_highlights(
                theme,
                text.len(),
                strong_ranges,
                kind,
                url,
                style,
                mention_is_current_or_collective(block, current_user_id),
                true,
            );
            let line_widths = measure_styled_line_widths(
                &text,
                inline_flow_font_size(style),
                &highlights,
                window,
            );
            append_wrapped_inline_widths(&mut widest, &mut current_line_width, &line_widths);
        }
        return widest;
    }

    let mut text = String::new();
    let mut highlights = Vec::new();
    for block in blocks {
        let kind = block
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
        let (localized, strong_ranges) =
            localized_inline_block_text(locale, block, strong_markdown);
        let start = text.len();
        let local_highlights = inline_block_highlights(
            theme,
            localized.len(),
            strong_ranges,
            kind,
            url,
            block.get("style").unwrap_or(&Value::Null),
            mention_is_current_or_collective(block, current_user_id),
            kind == "styledText",
        );
        highlights.extend(
            local_highlights
                .into_iter()
                .map(|(range, style)| ((start + range.start)..(start + range.end), style)),
        );
        text.push_str(&localized);
    }

    measure_styled_line_widths(&text, 14., &highlights, window)
        .into_iter()
        .fold(0.0, f32::max)
}

fn append_wrapped_inline_widths(
    widest: &mut f32,
    current_line_width: &mut f32,
    line_widths: &[f32],
) {
    for (line_index, width) in line_widths.iter().enumerate() {
        if line_index > 0 {
            *current_line_width = *width;
        } else {
            *current_line_width += width;
        }
        *widest = (*widest).max(*current_line_width);
    }
}

fn measure_styled_line_widths(
    text: &str,
    font_size: f32,
    highlights: &[(Range<usize>, HighlightStyle)],
    window: &gpui::Window,
) -> Vec<f32> {
    let mut widths = Vec::new();
    let mut line_start = 0;
    for (newline_index, _) in text.match_indices('\n') {
        let line_end = if newline_index > line_start && text.as_bytes()[newline_index - 1] == b'\r'
        {
            newline_index - 1
        } else {
            newline_index
        };
        widths.push(measure_styled_line(
            &text[line_start..line_end],
            line_start..line_end,
            font_size,
            highlights,
            window,
        ));
        line_start = newline_index + 1;
    }
    widths.push(measure_styled_line(
        &text[line_start..],
        line_start..text.len(),
        font_size,
        highlights,
        window,
    ));
    widths
}

fn measure_styled_line(
    text: &str,
    source_range: Range<usize>,
    font_size: f32,
    highlights: &[(Range<usize>, HighlightStyle)],
    window: &gpui::Window,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }

    let mut local_highlights = highlights
        .iter()
        .filter_map(|(range, style)| {
            let start = range.start.max(source_range.start);
            let end = range.end.min(source_range.end);
            (start < end).then(|| {
                (
                    (start - source_range.start)..(end - source_range.start),
                    style.clone(),
                )
            })
        })
        .collect::<Vec<_>>();
    local_highlights = merge_highlights(local_highlights);

    let mut default_run = window.text_style().to_run(text.len());
    default_run.font.family =
        SharedString::from(crate::ui::theme::conversation_font_family().to_owned());
    default_run.font.weight = crate::ui::theme::conversation_font_weight();
    let mut runs = Vec::with_capacity(local_highlights.len() * 2 + 1);
    let mut cursor = 0;
    for (range, style) in local_highlights {
        if cursor < range.start {
            let mut run = default_run.clone();
            run.len = range.start - cursor;
            runs.push(run);
        }
        let mut run = default_run.clone();
        run.len = range.end - range.start;
        if let Some(weight) = style.font_weight {
            run.font.weight = weight;
        }
        if let Some(font_style) = style.font_style {
            run.font.style = font_style;
        }
        runs.push(run);
        cursor = range.end;
    }
    if cursor < text.len() {
        let mut run = default_run;
        run.len = text.len() - cursor;
        runs.push(run);
    }

    window
        .text_system()
        .layout_line(
            SharedString::from(text.to_owned()),
            px(font_size),
            &runs,
            None,
        )
        .width
        / px(1.)
}

enum InlineAction {
    Link(String),
    Profile {
        user_id: String,
        display_name: String,
    },
}

fn text_profile_hover_handler<T: 'static>(
    cx: &Context<T>,
    action: ProfileHoverAction<T>,
) -> TextProfileHoverHandler {
    let view = cx.entity().downgrade();
    Rc::new(move |user_id, display_name, hovered, position, app| {
        let _ = view.update(app, |this, cx| {
            action(
                this,
                user_id.clone(),
                display_name.clone(),
                hovered,
                position,
                cx,
            );
        });
    })
}

fn render_inline_segments<T: 'static>(
    blocks: &[Value],
    theme: Theme,
    locale: Locale,
    outgoing: bool,
    strong_markdown: bool,
    current_user_id: &str,
    selection_width: f32,
    cx: &Context<T>,
    on_open_link: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    on_profile_requested: Rc<dyn Fn(&mut T, String, String, &mut Context<T>)>,
    on_profile_hover: ProfileHoverAction<T>,
    message_id: &str,
    index: usize,
    chat_id: &str,
    media_urls: &Value,
    image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
) -> AnyElement {
    if needs_individual_inline_flow(blocks) {
        return render_inline_flow_with_metrics(
            blocks,
            theme,
            locale,
            outgoing,
            strong_markdown,
            current_user_id,
            selection_width,
            cx,
            on_open_link,
            on_profile_requested,
            on_profile_hover,
            message_id,
            index,
            chat_id,
            media_urls,
            image_cache,
        );
    }

    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut code_font_ranges: Vec<Range<usize>> = Vec::new();
    let mut ranges = Vec::new();
    let mut actions = Vec::new();
    let mut profile_hover_targets = Vec::new();
    for block in blocks {
        let kind = block
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
        let start = text.len();
        let (localized, strong_ranges) =
            localized_inline_block_text(locale, block, strong_markdown);
        let label = inline_block_label(block);
        let range = start..start + localized.len();
        if range.is_empty() {
            continue;
        }
        let block_highlights = inline_block_highlights(
            theme,
            localized.len(),
            strong_ranges,
            kind,
            url,
            block.get("style").unwrap_or(&Value::Null),
            mention_is_current_or_collective(block, current_user_id),
            kind == "styledText",
        );
        highlights.extend(
            block_highlights
                .into_iter()
                .map(|(range, style)| ((start + range.start)..(start + range.end), style)),
        );
        if kind == "inlineCode" {
            highlights.push((
                range.clone(),
                HighlightStyle {
                    background_color: Some(rgb(theme.color_rgb("surface3")).into()),
                    ..Default::default()
                },
            ));
            if let Some(previous) = code_font_ranges.last_mut()
                && previous.end == range.start
            {
                previous.end = range.end;
            } else {
                code_font_ranges.push(range.clone());
            }
        }
        match kind {
            "mention" => {
                let display_name = label.strip_prefix('@').unwrap_or(label);
                if !display_name.eq_ignore_ascii_case("everyone")
                    && !display_name.eq_ignore_ascii_case("todos")
                    && !display_name.is_empty()
                    && let Some(user_id) = block
                        .get("userId")
                        .or_else(|| block.get("user_id"))
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                {
                    ranges.push(range.clone());
                    actions.push(InlineAction::Profile {
                        user_id: user_id.to_owned(),
                        display_name: display_name.to_owned(),
                    });
                    profile_hover_targets.push((
                        range,
                        user_id.to_owned(),
                        display_name.to_owned(),
                    ));
                }
            }
            "link" if safe_http_url(url) => {
                ranges.push(range);
                actions.push(InlineAction::Link(url.to_owned()));
            }
            _ => {}
        }
        text.push_str(&localized);
    }
    let highlights = merge_highlights(highlights);
    let on_click: Option<Rc<dyn Fn(usize, &mut gpui::App)>> = if actions.is_empty() {
        None
    } else {
        let view = cx.entity().downgrade();
        Some(Rc::new(move |offset, app| {
            let Some(action_index) = ranges.iter().position(|range| range.contains(&offset)) else {
                return;
            };
            let _ = view.update(app, |this, cx| match &actions[action_index] {
                InlineAction::Link(url) => on_open_link(this, url.clone(), cx),
                InlineAction::Profile {
                    user_id,
                    display_name,
                } => on_profile_requested(this, user_id.clone(), display_name.clone(), cx),
            });
        }))
    };
    let on_profile_hover = (!profile_hover_targets.is_empty())
        .then(|| text_profile_hover_handler(cx, on_profile_hover));
    SelectableMessageText {
        theme,
        locale,
        outgoing,
        message_id: message_id.to_owned(),
        index,
        text,
        highlights,
        font_family_overrides: code_font_ranges
            .into_iter()
            .map(|range| (range, SharedString::from("monospace")))
            .collect(),
        profile_hover_targets,
        on_profile_hover,
        on_click,
        width: selection_width,
        font_size: 14.,
        line_height: 20.,
        inline: false,
    }
    .into_any_element()
}

#[derive(gpui::IntoElement)]
struct SelectableMessageText {
    theme: Theme,
    locale: Locale,
    outgoing: bool,
    message_id: String,
    index: usize,
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    font_family_overrides: Vec<(Range<usize>, SharedString)>,
    profile_hover_targets: Vec<(Range<usize>, String, String)>,
    on_profile_hover: Option<TextProfileHoverHandler>,
    on_click: Option<Rc<dyn Fn(usize, &mut gpui::App)>>,
    width: f32,
    font_size: f32,
    line_height: f32,
    inline: bool,
}

impl gpui::RenderOnce for SelectableMessageText {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let width = self.width.max(1.);
        let font_size = self.font_size.max(1.);
        let line_height = self.line_height.max(font_size);
        let text_color = self.theme.color_rgb(if self.outgoing {
            "messageOutgoingText"
        } else {
            "messageIncomingText"
        });
        let mut run = window.text_style().to_run(self.text.len());
        run.font.weight = crate::ui::theme::conversation_font_weight();
        run.font.family =
            SharedString::from(crate::ui::theme::conversation_font_family().to_owned());
        run.color = rgb(text_color).into();
        let runs = selectable_message_text_runs(
            run,
            self.text.len(),
            &self.highlights,
            &self.font_family_overrides,
        );
        let (width, height) = if self.text.is_empty() {
            (width, line_height)
        } else {
            let natural_width = window
                .text_system()
                .shape_text(
                    SharedString::from(self.text.clone()),
                    px(font_size),
                    &runs,
                    None,
                    None,
                )
                .ok()
                .map(|lines| {
                    lines
                        .iter()
                        .map(|line| line.size(px(line_height)).width / px(1.))
                        .fold(0.0_f32, f32::max)
                })
                .unwrap_or(line_height);
            let width = if self.inline {
                natural_width.max(1.).min(width)
            } else {
                width
            };
            let height = window
                .text_system()
                .shape_text(
                    SharedString::from(self.text.clone()),
                    px(font_size),
                    &runs,
                    Some(px(width)),
                    None,
                )
                .ok()
                .map(|lines| {
                    lines
                        .iter()
                        .map(|line| line.size(px(line_height)).height / px(1.))
                        .sum::<f32>()
                })
                .unwrap_or(line_height)
                .max(line_height);
            (width, height)
        };
        let mut state_hasher = DefaultHasher::new();
        self.message_id.hash(&mut state_hasher);
        self.index.hash(&mut state_hasher);
        let state_key = state_hasher.finish() as usize;
        let input = window.use_keyed_state(state_key, cx, |_, cx| {
            TeamTextArea::new(
                cx,
                self.theme,
                self.locale,
                "",
                "",
                self.text.clone(),
                width,
                height,
                self.theme.color("transparent"),
                self.theme.line,
                |_, _| {},
            )
            .with_id(SharedString::from(format!(
                "message-selectable-text-{}-{}",
                self.message_id, self.index
            )))
            .with_text_metrics(font_size, line_height)
            .with_read_only()
            .without_frame()
        });
        let profile_hover_targets = self.profile_hover_targets.clone();
        let on_profile_hover = self.on_profile_hover.clone();
        input.update(cx, |field, cx| {
            field.set_theme_locale(self.theme, self.locale, cx);
            field.set_text(self.text.clone(), cx);
            field.configure_text_color(text_color, cx);
            field.configure_highlights(self.highlights.clone(), cx);
            field.configure_font_family_overrides(self.font_family_overrides.clone(), cx);
            field.configure_profile_hovers(profile_hover_targets, on_profile_hover, cx);
            field.configure_click_handler(self.on_click.clone());
            field.configure_metrics(font_size, line_height, 0., 0., cx);
            field.configure_size(width, height, cx);
        });
        if self.inline {
            div()
                .w(px(width))
                .h(px(height))
                .child(input.clone())
                .into_any_element()
        } else {
            input.clone().into_any_element()
        }
    }
}

fn selectable_message_text_runs(
    base: gpui::TextRun,
    text_len: usize,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_family_overrides: &[(Range<usize>, SharedString)],
) -> Vec<gpui::TextRun> {
    if text_len == 0 {
        return Vec::new();
    }

    let mut boundaries = vec![0, text_len];
    for (range, _) in highlights {
        boundaries.push(range.start.min(text_len));
        boundaries.push(range.end.min(text_len));
    }
    for (range, _) in font_family_overrides {
        boundaries.push(range.start.min(text_len));
        boundaries.push(range.end.min(text_len));
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    boundaries
        .windows(2)
        .filter_map(|bounds| {
            let start = bounds[0];
            let end = bounds[1];
            if start >= end {
                return None;
            }

            let mut run = gpui::TextRun {
                len: end - start,
                ..base.clone()
            };
            for (range, highlight) in highlights {
                if range.start >= end || range.end <= start {
                    continue;
                }
                run.color = highlight.color.unwrap_or(run.color);
                run.background_color = highlight.background_color.or(run.background_color);
                run.font.weight = highlight.font_weight.unwrap_or(run.font.weight);
                run.font.style = highlight.font_style.unwrap_or(run.font.style);
                run.underline = highlight.underline.or(run.underline);
                run.strikethrough = highlight.strikethrough.or(run.strikethrough);
            }
            for (range, family) in font_family_overrides {
                if range.start < end && range.end > start {
                    run.font.family = family.clone();
                }
            }
            Some(run)
        })
        .collect()
}

fn render_inline_flow_with_metrics<T: 'static>(
    blocks: &[Value],
    theme: Theme,
    locale: Locale,
    outgoing: bool,
    strong_markdown: bool,
    current_user_id: &str,
    selection_width: f32,
    cx: &Context<T>,
    on_open_link: Rc<dyn Fn(&mut T, String, &mut Context<T>)>,
    on_profile_requested: Rc<dyn Fn(&mut T, String, String, &mut Context<T>)>,
    on_profile_hover: ProfileHoverAction<T>,
    message_id: &str,
    index: usize,
    chat_id: &str,
    media_urls: &Value,
    image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
) -> AnyElement {
    let children = blocks.iter().enumerate().filter_map(|(segment, block)| {
        let kind = block
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if is_inline_emoji_image(block) {
            let source = resolve_image_url(block, media_urls, chat_id, message_id);
            let name = block
                .get("alt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("emoji");
            let fallback = if source.is_empty() {
                div()
                    .text_size(px(11.))
                    .child(format!(":{name}:"))
                    .into_any_element()
            } else {
                let mut image = img(super::message_image_tile::image_source(&source))
                    .size(px(18.))
                    .object_fit(ObjectFit::Contain);
                if let Some(cache) = image_cache.as_ref() {
                    image = image.image_cache(cache);
                }
                let fallback_name = name.to_owned();
                image
                    .with_fallback(move || {
                        div()
                            .text_size(px(11.))
                            .child(format!(":{fallback_name}:"))
                            .into_any_element()
                    })
                    .into_any_element()
            };
            return Some(
                div()
                    .id(SharedString::from(format!(
                        "message-inline-emoji-{message_id}-{index}-{segment}"
                    )))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(18.))
                    .h(px(18.))
                    .child(fallback)
                    .into_any_element(),
            );
        }
        let style = block.get("style").unwrap_or(&Value::Null);
        let url = block.get("url").and_then(Value::as_str).unwrap_or_default();
        let (text, strong_ranges) = localized_inline_block_text(locale, block, strong_markdown);
        let label = inline_block_label(block);
        if text.is_empty() {
            return None;
        }

        let baseline = style.get("baseline").and_then(Value::as_str);
        let font_size = inline_flow_font_size(style);
        let font_family_overrides = if kind == "inlineCode" {
            vec![(0..text.len(), SharedString::from("monospace"))]
        } else {
            Vec::new()
        };
        let mut highlights = inline_block_highlights(
            theme,
            text.len(),
            strong_ranges,
            kind,
            url,
            style,
            mention_is_current_or_collective(block, current_user_id),
            true,
        );
        if kind == "inlineCode" {
            highlights.push((
                0..text.len(),
                HighlightStyle {
                    background_color: Some(rgb(theme.color_rgb("surface3")).into()),
                    ..Default::default()
                },
            ));
        }

        let action = match kind {
            "link" if safe_http_url(url) => Some(InlineAction::Link(url.to_owned())),
            "mention" => {
                let display_name = label.strip_prefix('@').unwrap_or(label);
                block
                    .get("userId")
                    .or_else(|| block.get("user_id"))
                    .and_then(Value::as_str)
                    .filter(|user_id| {
                        !user_id.is_empty()
                            && !display_name.eq_ignore_ascii_case("everyone")
                            && !display_name.eq_ignore_ascii_case("todos")
                            && !display_name.is_empty()
                    })
                    .map(|user_id| InlineAction::Profile {
                        user_id: user_id.to_owned(),
                        display_name: display_name.to_owned(),
                    })
            }
            _ => None,
        };
        let profile_hover_targets = match action.as_ref() {
            Some(InlineAction::Profile {
                user_id,
                display_name,
            }) => vec![(0..text.len(), user_id.clone(), display_name.clone())],
            _ => Vec::new(),
        };
        let on_click = action.map(|action| {
            let view = cx.entity().downgrade();
            let on_open_link = on_open_link.clone();
            let on_profile_requested = on_profile_requested.clone();
            Rc::new(move |_: usize, app: &mut gpui::App| {
                let _ = view.update(app, |this, cx| match &action {
                    InlineAction::Link(url) => on_open_link(this, url.clone(), cx),
                    InlineAction::Profile {
                        user_id,
                        display_name,
                    } => on_profile_requested(this, user_id.clone(), display_name.clone(), cx),
                });
            }) as Rc<dyn Fn(usize, &mut gpui::App)>
        });
        let on_profile_hover = (!profile_hover_targets.is_empty())
            .then(|| text_profile_hover_handler(cx, on_profile_hover.clone()));
        let body = SelectableMessageText {
            theme,
            locale,
            outgoing,
            message_id: message_id.to_owned(),
            index: index + segment,
            text,
            highlights: merge_highlights(highlights),
            font_family_overrides,
            profile_hover_targets,
            on_profile_hover,
            on_click,
            width: selection_width,
            font_size,
            line_height: (font_size + 4.).max(14.),
            inline: true,
        }
        .into_any_element();

        let mut span = div().min_w(px(0.)).child(body);
        if kind == "inlineCode" {
            span = span
                .flex_none()
                .px(px(4.))
                .rounded(px(3.))
                .bg(rgb(theme.color_rgb("surface3")))
                .font_family("monospace");
        }
        span = match baseline {
            Some("superscript" | "super") => span.relative().top(px(-3.)),
            Some("subscript" | "sub") => span.relative().top(px(3.)),
            _ => span,
        };
        Some(span.into_any_element())
    });

    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_baseline()
        .children(children)
        .into_any_element()
}

fn highlight_is_plain(style: &HighlightStyle) -> bool {
    style.color.is_none()
        && style.font_weight.is_none()
        && style.font_style.is_none()
        && style.background_color.is_none()
        && style.underline.is_none()
        && style.strikethrough.is_none()
        && style.fade_out.is_none()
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
            style.strikethrough = next.strikethrough.or(style.strikethrough);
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

pub(super) fn styled_markdown_text(
    locale: Locale,
    value: &str,
    strong_markdown: bool,
) -> StyledText {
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

#[derive(Default)]
struct MessageCarouselState {
    page_index: usize,
}

#[derive(gpui::IntoElement)]
struct MessageCarousel {
    key: SharedString,
    theme: Theme,
    initial_page: usize,
    pages: Vec<AnyElement>,
}

impl gpui::RenderOnce for MessageCarousel {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.message_content_view.MessageCarousel");
        let page_count = self.pages.len();
        if page_count == 0 {
            return div().into_any_element();
        }

        let theme = self.theme;
        let state =
            window.use_keyed_state(format!("message-carousel-page-{}", self.key), cx, |_, _| {
                MessageCarouselState {
                    page_index: self.initial_page.min(page_count - 1),
                }
            });
        let page_index = state.read(cx).page_index.min(page_count - 1);
        let page = self
            .pages
            .into_iter()
            .nth(page_index)
            .unwrap_or_else(|| div().into_any_element());

        let mut carousel = div()
            .id(SharedString::from(format!("message-carousel-{}", self.key)))
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(page);

        if page_count > 1 {
            let previous_state = state.clone();
            let previous = div()
                .id(SharedString::from(format!(
                    "message-carousel-previous-{}",
                    self.key
                )))
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .text_color(rgb(theme.muted))
                .when(page_index > 0, |button| {
                    button
                        .cursor_pointer()
                        .hover(|button| button.bg(rgb(theme.color_rgb("surface3"))))
                        .on_click(move |_, _, cx| {
                            previous_state.update(cx, |state, cx| {
                                state.page_index = state.page_index.saturating_sub(1);
                                cx.notify();
                            });
                        })
                })
                .child("‹");

            let next_state = state.clone();
            let next = div()
                .id(SharedString::from(format!(
                    "message-carousel-next-{}",
                    self.key
                )))
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .text_color(rgb(theme.muted))
                .when(page_index + 1 < page_count, |button| {
                    button
                        .cursor_pointer()
                        .hover(|button| button.bg(rgb(theme.color_rgb("surface3"))))
                        .on_click(move |_, _, cx| {
                            next_state.update(cx, |state, cx| {
                                state.page_index = (state.page_index + 1).min(page_count - 1);
                                cx.notify();
                            });
                        })
                })
                .child("›");

            let page_label = format!("{} / {page_count}", page_index + 1);
            carousel = carousel.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .child(previous)
                    .child(
                        div()
                            .min_w(px(42.))
                            .text_center()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(page_label),
                    )
                    .child(next),
            );
        }

        carousel.into_any_element()
    }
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
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.message_content_view.CodeBlock");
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
                theme.color("transparent"),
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
    current_user_id: &str,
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
            .font_weight(
                if mention_is_current_or_collective(block, current_user_id) {
                    FontWeight::MEDIUM
                } else {
                    crate::ui::theme::conversation_font_weight()
                },
            )
            .text_color(rgb(
                if mention_is_current_or_collective(block, current_user_id) {
                    theme.color_rgb("messageInlineMention")
                } else {
                    theme.color_rgb("messageInlinePersonMention")
                },
            ))
            .child(localize_backend_text(locale, text))
            .into_any_element(),
        "inlineCode" => div()
            .flex()
            .px(px(4.))
            .rounded(px(3.))
            .bg(rgb(theme.color_rgb("surface3")))
            .text_size(px(12.))
            .font_family("monospace")
            .text_color(rgb(theme.text))
            .child(
                block
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            )
            .into_any_element(),
        "richPreview" => super::message_link_preview::MessageLinkPreview {
            locale,
            url: block
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            title: block
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(tr_static(
                    locale,
                    "message-content.sharedVideo",
                    "Vídeo compartilhado",
                ))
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
                    locale,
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
                .unwrap_or(tr_static(
                    locale,
                    "message-content.quotedMessage",
                    "Mensagem citada",
                ));
            let time = block
                .get("time")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let time = super::message_timeline::format_quote_time(time, locale);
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
                                    format!("{} {time}", localize_backend_text(locale, sender))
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
        "horizontalRule" => div()
            .w_full()
            .h(px(1.))
            .bg(rgb(theme.line))
            .into_any_element(),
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
                .unwrap_or(tr_static(
                    locale,
                    "message-content.conversationActivity",
                    "Atividade da conversa",
                ));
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

fn parse_markup_color(value: &str) -> Option<u32> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            6 => hex.to_owned(),
            _ => return None,
        };
        return u32::from_str_radix(&hex, 16).ok();
    }
    Some(match value.to_ascii_lowercase().as_str() {
        "black" => 0x000000,
        "white" => 0xffffff,
        "red" => 0xff0000,
        "green" => 0x008000,
        "blue" => 0x0000ff,
        "yellow" => 0xffff00,
        "orange" => 0xffa500,
        "purple" => 0x800080,
        "gray" | "grey" => 0x808080,
        "cyan" => 0x00ffff,
        "magenta" => 0xff00ff,
        "navy" => 0x000080,
        "teal" => 0x008080,
        _ => return None,
    })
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
    fn headings_render_at_regular_weight_and_explicit_bold_stays_bold() {
        let heading = inline_block_highlights(
            Theme::dark(),
            4,
            Vec::new(),
            "text",
            "",
            &serde_json::json!({"headingLevel": 1, "bold": false}),
            false,
            true,
        );
        assert_eq!(heading[0].1.font_weight, Some(FontWeight::NORMAL));

        let emphasized_heading = inline_block_highlights(
            Theme::dark(),
            4,
            Vec::new(),
            "text",
            "",
            &serde_json::json!({"headingLevel": 1, "bold": true}),
            false,
            true,
        );
        assert_eq!(emphasized_heading[0].1.font_weight, Some(FontWeight::BOLD));
    }

    #[test]
    fn old_cached_heading_weight_is_normalized_without_losing_explicit_runs() {
        let body = "<h1>Victor <strong>de Oliveira</strong> Goncalves</h1>";
        let parsed = crate::infrastructure::remote::message_content::parse_message_content(
            body,
            Vec::new(),
            Vec::new(),
        );
        let expected = serde_json::to_value(&parsed).expect("parsed content serializes");
        let mut legacy = expected.clone();
        for block in legacy["blocks"].as_array_mut().expect("blocks array") {
            if block["style"]["headingLevel"].as_u64().is_some() {
                block["style"]["bold"] = Value::Bool(true);
            }
        }

        normalize_legacy_heading_weight(&mut legacy, body);

        assert_eq!(legacy["blocks"], expected["blocks"]);
    }

    #[test]
    fn legacy_heading_repair_does_not_replace_translation_with_source_text() {
        let translated_body = "<h1>Translated heading</h1>";
        let source_body = "<h1>Original heading</h1>";
        let parsed = crate::infrastructure::remote::message_content::parse_message_content(
            translated_body,
            Vec::new(),
            Vec::new(),
        );
        let mut translated = serde_json::to_value(parsed).expect("parsed content serializes");
        translated["blocks"][0]["style"]["bold"] = Value::Bool(true);
        let before = translated["blocks"].clone();

        normalize_legacy_heading_weight(&mut translated, source_body);

        assert_eq!(translated["blocks"], before);
    }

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

#[cfg(all(test, feature = "test-support"))]
mod intrinsic_sizing_visual_tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, Window, div, px, size};

    const HEADING_HTML: &str = "<h1>Victor de Oliveira Goncalves</h1>";
    const EXPLICIT_BREAK_HTML: &str = "<h1>Victor de<br>Oliveira Goncalves</h1>";

    struct BubbleProbe {
        markup: String,
        measurements: std::sync::Arc<std::sync::Mutex<Option<(f32, f32, f32, f32)>>>,
    }

    impl Render for BubbleProbe {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let content = crate::infrastructure::remote::message_content::parse_message_content(
                &self.markup,
                Vec::new(),
                Vec::new(),
            );
            let content_value = serde_json::to_value(content).expect("content serializes");
            let mut view = MessageContentView::new(Theme::dark(), Locale::PtBr, "");
            view.content_json = serde_json::to_string(&content_value).expect("content JSON");
            let metrics = view.compute_layout_metrics(&content_value, window);
            let plain_width = measure_text(
                "Victor de Oliveira Goncalves",
                14.,
                crate::ui::theme::conversation_font_weight(),
                Some(crate::ui::theme::conversation_font_family()),
                window,
            );
            let unicode_width = measure_styled_line_widths("Olá 👩🏽‍💻 東京", 14., &[], window)
                .into_iter()
                .fold(0., f32::max);
            let mixed = crate::infrastructure::remote::message_content::parse_message_content(
                "<p>Olá <b>Victor de Oliveira</b> e <i>equipe</i></p>",
                Vec::new(),
                Vec::new(),
            );
            let mixed_width = view
                .compute_layout_metrics(
                    &serde_json::to_value(mixed).expect("mixed content serializes"),
                    window,
                )
                .max_content_width;
            *self.measurements.lock().expect("measurement lock") = Some((
                metrics.max_content_width,
                plain_width,
                unicode_width,
                mixed_width,
            ));
            let available_width = (window.bounds().size.width / px(1.) - 64.)
                .max(100.)
                .min(800.);
            let width = super::super::message_timeline::fit_content_bubble_width(
                metrics.max_content_width,
                30.,
                0.,
                available_width,
            );
            let body = view.render_with_actions(
                cx,
                |_, _, _| {},
                |_, _, _, _| {},
                |_, _, _| {},
                |_, _, _| {},
            );

            div().size_full().child(
                div()
                    .debug_selector(|| "fit-content-message-bubble".to_owned())
                    .w(px(width))
                    .font_family(crate::ui::theme::conversation_font_family())
                    .font_weight(crate::ui::theme::conversation_font_weight())
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .px(px(15.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .child(body),
            )
        }
    }

    #[gpui::test]
    fn heading_uses_max_content_and_wraps_only_at_the_available_limit(cx: &mut TestAppContext) {
        let measurements = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (_, visual) = cx.add_window_view(|_, _| BubbleProbe {
            markup: HEADING_HTML.to_owned(),
            measurements: std::sync::Arc::clone(&measurements),
        });
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        let wide = visual
            .debug_bounds("fit-content-message-bubble")
            .expect("heading bubble should be laid out");
        let (heading_width, plain_width, unicode_width, mixed_width) = measurements
            .lock()
            .expect("measurement lock")
            .expect("render recorded shaped widths");
        assert!(heading_width > plain_width * 1.3);
        assert!(unicode_width > 0.);
        assert!(mixed_width > 0.);
        assert_eq!(wide.size.width / px(1.), heading_width + 30.);

        visual.simulate_resize(size(px(300.), px(500.)));
        visual.run_until_parked();
        let narrow = visual
            .debug_bounds("fit-content-message-bubble")
            .expect("narrow heading bubble should be laid out");

        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        let widened_again = visual
            .debug_bounds("fit-content-message-bubble")
            .expect("resized heading bubble should be laid out");

        assert!(wide.size.width > narrow.size.width);
        assert!(
            narrow.size.height > wide.size.height,
            "wide={:?}, narrow={:?}",
            wide.size,
            narrow.size
        );
        assert_eq!(widened_again.size.height, wide.size.height);
    }

    #[gpui::test]
    fn short_messages_stay_compact(cx: &mut TestAppContext) {
        let measurements = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (_, visual) = cx.add_window_view(|_, _| BubbleProbe {
            markup: "Oi".to_owned(),
            measurements: std::sync::Arc::clone(&measurements),
        });
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        let short = visual
            .debug_bounds("fit-content-message-bubble")
            .expect("short message bubble should be laid out");
        assert!(short.size.width < px(120.));
    }

    #[gpui::test]
    fn long_headings_respect_the_maximum_width(cx: &mut TestAppContext) {
        let measurements = std::sync::Arc::new(std::sync::Mutex::new(None));
        let long_heading = format!("<h1>{}</h1>", "Victor de Oliveira Goncalves ".repeat(30));
        let (_, visual) = cx.add_window_view(|_, _| BubbleProbe {
            markup: long_heading,
            measurements: std::sync::Arc::clone(&measurements),
        });
        visual.simulate_resize(size(px(1400.), px(900.)));
        visual.run_until_parked();
        let long = visual
            .debug_bounds("fit-content-message-bubble")
            .expect("long heading bubble should be laid out");
        assert_eq!(long.size.width, px(800.));
        assert!(long.size.height > px(40.));
    }

    #[test]
    fn html_heading_keeps_user_inserted_line_breaks() {
        let content = crate::infrastructure::remote::message_content::parse_message_content(
            EXPLICIT_BREAK_HTML,
            Vec::new(),
            Vec::new(),
        );
        let text = content
            .blocks
            .iter()
            .filter_map(|block| match block {
                crate::domain::message_content::MessageBlock::Text { text }
                | crate::domain::message_content::MessageBlock::StyledText { text, .. } => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect::<String>();

        assert!(text.contains("Victor de\nOliveira Goncalves"));
    }
}
