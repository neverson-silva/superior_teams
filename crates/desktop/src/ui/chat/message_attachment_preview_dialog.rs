use self::media::{
    GifFrame, MediaLoad, PdfPage, decode_gif_frames, render_pdf_pages, trace_buffers,
};
use super::message_content_view::{MessageAttachmentPreviewRequest, MessageImageSourceRect};
use crate::infrastructure::local::attachment_file::resolve_media_path;
use crate::infrastructure::local::attachment_media_preview::{
    AudioPlayback, DecodedVideoFrame, VideoPlayback, create_audio_playback, create_video_playback,
};
use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr, tr_args},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, FocusHandle, Focusable, ImageSource, MouseButton, ObjectFit,
    Render, Subscription, Task, Window, div, img, prelude::*, px, rgb,
};
use serde_json::Value;
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod media;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageAttachmentPreviewDialogIntent {
    Download { name: String, path: String },
}

type IntentHandler = Rc<dyn Fn(MessageAttachmentPreviewDialogIntent)>;

/// Modal preview shell for message attachments.
///
/// PDF pages and GIF frames are rendered on blocking workers. Audio codecs,
/// H.264 decoding, and native audio output are provided by the local media
/// engine; unsupported containers and codecs return an explicit preview error.
pub struct MessageAttachmentPreviewDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub request: Option<MessageAttachmentPreviewRequest>,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    drag_anchor: Option<(f32, f32, f32, f32)>,
    image_index: usize,
    loaded_image_dimensions: Option<(u32, u32)>,
    image_load_failed: bool,
    image_loader_enabled: bool,
    image_loader_generation: u64,
    media_load: Option<MediaLoad>,
    pdf_pages: Vec<PdfPage>,
    pdf_loading: bool,
    pdf_error: Option<String>,
    gif_clock: Option<Task<()>>,
    gif_path: Option<String>,
    gif_frames: Vec<GifFrame>,
    gif_frame_index: usize,
    gif_playing: bool,
    gif_loading: bool,
    gif_error: Option<String>,
    audio_generation: u64,
    audio_clock_generation: u64,
    audio_path: Option<String>,
    audio: Option<AudioPlayback>,
    audio_load_cancel: Option<CancelOnDrop>,
    audio_loading: bool,
    audio_error: Option<String>,
    audio_position_ms: u64,
    audio_duration_ms: u64,
    video_generation: u64,
    video_clock_generation: u64,
    video_seek_generation: u64,
    video_path: Option<String>,
    video_player: Option<VideoPlayback>,
    video_current_frame: Option<VideoFrame>,
    video_load_cancel: Option<CancelOnDrop>,
    video_loading: bool,
    video_error: Option<String>,
    video_playing: bool,
    video_position_ms: u64,
    video_duration_ms: u64,
    video_audio_error: Option<String>,
    on_intent: Option<IntentHandler>,
    focus_handle: Option<FocusHandle>,
    window_close: Option<Subscription>,
    was_visible: bool,
    closing: bool,
    transition_generation: u64,
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone)]
struct VideoFrame {
    image: Arc<gpui::RenderImage>,
}

struct VideoPlaybackStartup {
    player: VideoPlayback,
    initial_frame: VideoFrame,
    duration_ms: u64,
    audio: Option<AudioPlayback>,
    audio_error: Option<String>,
}

fn create_video_preview_for_ui(
    source: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<VideoPlaybackStartup, String> {
    let path = resolve_media_path(source)?;
    let mut startup = create_video_playback(path, cancelled)?;
    let initial_frame = decoded_video_frame_to_ui(startup.initial_frame)
        .ok_or_else(|| "Native video frame has an invalid preview layout".to_owned())?;
    Ok(VideoPlaybackStartup {
        player: startup.player,
        initial_frame,
        duration_ms: startup.duration_ms,
        audio: startup.audio.take(),
        audio_error: startup.audio_error,
    })
}

fn decoded_video_frame_to_ui(frame: DecodedVideoFrame) -> Option<VideoFrame> {
    let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels)?;
    let image = crate::ui::app::video_preview_to_render_image(image)?;
    Some(VideoFrame { image })
}

#[derive(Clone, Copy)]
struct ImageFrameRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl ImageFrameRect {
    fn from_source_rect(rect: MessageImageSourceRect) -> Self {
        // Qt maps the tile origin to viewer.contentItem, then applies those content-item
        // coordinates inside imageArea, which starts at (64, 72). Preserve that offset
        // when matching the existing Qt animation, including its visible initial jump.
        Self {
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        }
    }
}

impl MessageAttachmentPreviewDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            request: None,
            zoom: 1.0,
            pan_x: 0.,
            pan_y: 0.,
            drag_anchor: None,
            image_index: 0,
            loaded_image_dimensions: None,
            image_load_failed: false,
            image_loader_enabled: true,
            image_loader_generation: 0,
            media_load: None,
            pdf_pages: Vec::new(),
            pdf_loading: false,
            pdf_error: None,
            gif_clock: None,
            gif_path: None,
            gif_frames: Vec::new(),
            gif_frame_index: 0,
            gif_playing: false,
            gif_loading: false,
            gif_error: None,
            audio_generation: 0,
            audio_clock_generation: 0,
            audio_path: None,
            audio: None,
            audio_load_cancel: None,
            audio_loading: false,
            audio_error: None,
            audio_position_ms: 0,
            audio_duration_ms: 0,
            video_generation: 0,
            video_clock_generation: 0,
            video_seek_generation: 0,
            video_path: None,
            video_player: None,
            video_current_frame: None,
            video_load_cancel: None,
            video_loading: false,
            video_error: None,
            video_playing: false,
            video_position_ms: 0,
            video_duration_ms: 0,
            video_audio_error: None,
            on_intent: None,
            focus_handle: None,
            window_close: None,
            was_visible: false,
            closing: false,
            transition_generation: 0,
        }
    }

    pub fn open(&mut self, request: MessageAttachmentPreviewRequest, cx: &mut Context<Self>) {
        self.clear_raster_preview(cx);
        let pdf_path = match &request {
            MessageAttachmentPreviewRequest::Pdf { path, .. } => Some(path.clone()),
            _ => None,
        };
        let audio_path = match &request {
            MessageAttachmentPreviewRequest::Media {
                path,
                content_type,
                playable: true,
                ..
            } if content_type.starts_with("audio/") => Some(path.clone()),
            _ => None,
        };
        let video_path = match &request {
            MessageAttachmentPreviewRequest::Media {
                path,
                content_type,
                playable: true,
                ..
            } if content_type.starts_with("video/") => Some(path.clone()),
            _ => None,
        };
        if let MessageAttachmentPreviewRequest::Image { active_index, .. } = &request {
            self.image_index = *active_index;
        }
        self.loaded_image_dimensions = None;
        self.image_load_failed = false;
        self.image_loader_enabled = true;
        self.image_loader_generation = self.image_loader_generation.wrapping_add(1);
        self.zoom = 1.0;
        self.pan_x = 0.;
        self.pan_y = 0.;
        self.drag_anchor = None;
        self.request = Some(request);
        self.visible = true;
        self.closing = false;
        self.was_visible = false;
        self.transition_generation = self.transition_generation.wrapping_add(1);
        self.zoom = 1.0;
        self.pdf_loading = pdf_path.is_some();
        self.audio_generation = self.audio_generation.wrapping_add(1);
        self.audio_clock_generation = self.audio_clock_generation.wrapping_add(1);
        self.audio_load_cancel = None;
        self.audio_path = audio_path;
        self.audio = None;
        self.audio_loading = false;
        self.audio_error = None;
        self.audio_position_ms = 0;
        self.audio_duration_ms = 0;
        self.video_generation = self.video_generation.wrapping_add(1);
        self.video_clock_generation = self.video_clock_generation.wrapping_add(1);
        self.video_seek_generation = self.video_seek_generation.wrapping_add(1);
        self.video_load_cancel = None;
        self.video_path = video_path.clone();
        self.video_player = None;
        self.set_video_current_frame(None, cx);
        self.video_loading = video_path.is_some();
        self.video_error = None;
        self.video_playing = false;
        self.video_position_ms = 0;
        self.video_duration_ms = 0;
        self.video_audio_error = None;
        if let Some(path) = self.current_image_path().filter(|path| is_gif_path(path)) {
            self.load_gif(path, cx);
        }
        if let Some(path) = pdf_path {
            self.media_load = Some(MediaLoad::spawn(
                path,
                render_pdf_pages,
                cx,
                |view, result, _| {
                    view.pdf_loading = false;
                    match result {
                        Ok(pages) => {
                            trace_buffers(
                                "attachment_preview_ready",
                                "pdf",
                                pages.iter().map(|page| &page.image),
                            );
                            view.pdf_pages = pages;
                        }
                        Err(error) => view.pdf_error = Some(error),
                    }
                },
            ));
        }
        if let Some(path) = video_path {
            let generation = self.video_generation;
            let cancel_flag = Arc::new(AtomicBool::new(false));
            self.video_load_cancel = Some(CancelOnDrop(cancel_flag.clone()));
            cx.spawn(
                async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    let decode_path = path.clone();
                    let result = cx
                        .background_executor()
                        .spawn(
                            async move { create_video_preview_for_ui(&decode_path, cancel_flag) },
                        )
                        .await;
                    let _ = view.update(cx, |view, cx| {
                        if !view.visible
                            || view.closing
                            || view.video_generation != generation
                            || view.video_path.as_deref() != Some(path.as_str())
                        {
                            if let Ok(mut startup) = result {
                                cx.drop_image(startup.initial_frame.image, None);
                                startup.player.stop();
                                drop(startup.audio);
                            }
                            return;
                        }
                        view.video_load_cancel = None;
                        view.video_loading = false;
                        match result {
                            Ok(mut startup) => {
                                view.video_duration_ms = startup.duration_ms;
                                view.set_video_current_frame(Some(startup.initial_frame), cx);
                                view.video_player = Some(startup.player);
                                view.video_audio_error = startup.audio_error;
                                if let Some(audio) = startup.audio.take() {
                                    view.audio_duration_ms = audio.duration_ms();
                                    audio.set_playing(false);
                                    view.audio = Some(audio);
                                }
                            }
                            Err(error) => view.video_error = Some(error),
                        }
                        cx.notify();
                    });
                },
            )
            .detach();
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.closing {
            return;
        }
        // Only still images use the return-to-thumbnail animation. Release
        // animated pixels and the request as soon as close is requested.
        if self.gif_path.is_some()
            || !matches!(
                self.request,
                Some(MessageAttachmentPreviewRequest::Image { .. })
            )
        {
            self.dismiss(cx);
            return;
        }
        self.closing = true;
        self.image_loader_generation = self.image_loader_generation.wrapping_add(1);
        self.transition_generation = self.transition_generation.wrapping_add(1);
        let generation = self.transition_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.transition_generation != generation || !this.closing {
                        return;
                    }
                    this.dismiss(cx);
                });
            },
        )
        .detach();
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.closing = false;
        self.was_visible = false;
        self.request = None;
        self.zoom = 1.0;
        self.pan_x = 0.;
        self.pan_y = 0.;
        self.drag_anchor = None;
        self.image_loader_generation = self.image_loader_generation.wrapping_add(1);
        self.image_loader_enabled = true;
        self.image_load_failed = false;
        self.loaded_image_dimensions = None;
        self.clear_raster_preview(cx);
        self.audio_generation = self.audio_generation.wrapping_add(1);
        self.audio_clock_generation = self.audio_clock_generation.wrapping_add(1);
        self.audio_load_cancel = None;
        self.audio_path = None;
        self.audio = None;
        self.audio_loading = false;
        self.audio_error = None;
        self.audio_position_ms = 0;
        self.audio_duration_ms = 0;
        self.video_generation = self.video_generation.wrapping_add(1);
        self.video_clock_generation = self.video_clock_generation.wrapping_add(1);
        self.video_seek_generation = self.video_seek_generation.wrapping_add(1);
        self.video_load_cancel = None;
        self.video_loading = false;
        self.video_playing = false;
        self.video_path = None;
        self.video_player = None;
        self.set_video_current_frame(None, cx);
        self.video_error = None;
        self.video_position_ms = 0;
        self.video_duration_ms = 0;
        self.video_audio_error = None;
        cx.notify();
    }

    fn set_video_current_frame(&mut self, next: Option<VideoFrame>, cx: &mut Context<Self>) {
        if let Some(previous) = std::mem::replace(&mut self.video_current_frame, next) {
            cx.drop_image(previous.image, None);
        }
    }

    fn clear_raster_preview(&mut self, cx: &mut Context<Self>) {
        self.media_load = None;
        self.clear_gif(cx);
        trace_buffers(
            "attachment_preview_released",
            "pdf",
            self.pdf_pages.iter().map(|page| &page.image),
        );
        for page in std::mem::take(&mut self.pdf_pages) {
            cx.drop_image(page.image, None);
        }
        self.pdf_loading = false;
        self.pdf_error = None;
    }

    fn clear_gif(&mut self, cx: &mut Context<Self>) {
        self.gif_clock = None;
        trace_buffers(
            "attachment_preview_released",
            "gif",
            self.gif_frames.iter().map(|frame| &frame.image),
        );
        for frame in std::mem::take(&mut self.gif_frames) {
            cx.drop_image(frame.image, None);
        }
        self.gif_path = None;
        self.gif_frame_index = 0;
        self.gif_playing = false;
        self.gif_loading = false;
        self.gif_error = None;
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn set_message_media_json(&mut self, message_media_json: &str, cx: &mut Context<Self>) {
        if !self.visible
            || self.closing
            || !matches!(
                self.request,
                Some(MessageAttachmentPreviewRequest::Image { .. })
            )
        {
            return;
        }
        let previous_path = self.current_image_path();
        let Ok(media_urls) = serde_json::from_str::<Value>(message_media_json) else {
            return;
        };
        let Some(MessageAttachmentPreviewRequest::Image {
            path,
            gallery,
            protected_gallery,
            protected_failed,
            active_index,
            ..
        }) = self.request.as_mut()
        else {
            return;
        };
        let mut changed = false;
        for (index, protected) in protected_gallery.iter().enumerate() {
            let Some(protected) = protected else {
                continue;
            };
            let key = serde_json::to_string(&[
                protected.chat_id.as_str(),
                protected.message_id.as_str(),
                protected.source_kind.as_str(),
                protected.source_value.as_str(),
            ])
            .unwrap_or_default();
            let Some(value) = media_urls.get(&key).and_then(Value::as_str) else {
                continue;
            };
            if index < gallery.len() {
                let resolved = if value == "error" {
                    String::new()
                } else {
                    value.to_owned()
                };
                if gallery[index] != resolved {
                    gallery[index] = resolved;
                    changed = true;
                }
            }
            if index < protected_failed.len() {
                let failed = value == "error";
                if protected_failed[index] != failed {
                    protected_failed[index] = failed;
                    changed = true;
                }
            }
        }
        if let Some(active) = gallery.get(*active_index).filter(|value| !value.is_empty())
            && path != active
        {
            *path = active.clone();
            changed = true;
        }
        if changed {
            let path = self.current_image_path();
            if path != previous_path {
                self.loaded_image_dimensions = None;
                self.image_load_failed = false;
                self.image_loader_enabled = true;
                self.image_loader_generation = self.image_loader_generation.wrapping_add(1);
                if let Some(path) = path {
                    self.load_gif(path, cx);
                }
            }
            cx.notify();
        }
    }

    pub fn set_intent_handler(
        &mut self,
        handler: impl Fn(MessageAttachmentPreviewDialogIntent) + 'static,
    ) {
        self.on_intent = Some(Rc::new(handler));
    }

    fn emit(&self, intent: MessageAttachmentPreviewDialogIntent) {
        if let Some(handler) = &self.on_intent {
            handler(intent);
        }
    }

    fn current_image_path(&self) -> Option<String> {
        let MessageAttachmentPreviewRequest::Image { path, gallery, .. } = self.request.as_ref()?
        else {
            return None;
        };
        Some(
            gallery
                .get(self.image_index.min(gallery.len().saturating_sub(1)))
                .unwrap_or(path)
                .clone(),
        )
    }

    fn navigate_image(&mut self, direction: isize, cx: &mut Context<Self>) {
        if !self.visible || self.closing {
            return;
        }
        let next_index = match self.request.as_mut() {
            Some(MessageAttachmentPreviewRequest::Image {
                gallery,
                active_index,
                ..
            }) if gallery.len() > 1 => {
                let count = gallery.len() as isize;
                let next = (self.image_index as isize + direction).rem_euclid(count) as usize;
                *active_index = next;
                Some(next)
            }
            _ => None,
        };
        if let Some(next_index) = next_index {
            self.image_index = next_index;
            self.image_loader_generation = self.image_loader_generation.wrapping_add(1);
            self.loaded_image_dimensions = None;
            self.image_load_failed = false;
            self.image_loader_enabled = true;
            self.zoom = 1.0;
            self.pan_x = 0.;
            self.pan_y = 0.;
            self.drag_anchor = None;
            if let Some(path) = self.current_image_path() {
                self.load_gif(path, cx);
            }
            cx.notify();
        }
    }

    fn zoom_by(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.zoom = (self.zoom + delta).clamp(1.0, 4.0);
        if self.zoom == 1.0 {
            self.pan_x = 0.;
            self.pan_y = 0.;
        }
        cx.notify();
    }

    fn load_gif(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.visible || self.closing {
            return;
        }
        if self.gif_path.as_deref() == Some(path.as_str()) {
            self.loaded_image_dimensions = self
                .gif_frames
                .first()
                .map(|frame| render_image_dimensions(&frame.image));
            return;
        }
        self.media_load = None;
        self.clear_gif(cx);
        if !is_gif_path(&path) {
            return;
        }
        self.gif_path = Some(path.clone());
        self.gif_loading = true;
        self.media_load = Some(MediaLoad::spawn(
            path,
            decode_gif_frames,
            cx,
            |view, result, cx| {
                view.gif_loading = false;
                match result {
                    Ok(frames) => {
                        trace_buffers(
                            "attachment_preview_ready",
                            "gif",
                            frames.iter().map(|frame| &frame.image),
                        );
                        view.loaded_image_dimensions = frames
                            .first()
                            .map(|frame| render_image_dimensions(&frame.image));
                        view.gif_frames = frames;
                        view.gif_playing = view.gif_frames.len() > 1;
                        if view.gif_playing {
                            view.start_gif_clock(cx);
                        }
                    }
                    Err(error) => view.gif_error = Some(error),
                }
            },
        ));
    }

    fn image_load_result(
        &mut self,
        path: &str,
        dimensions: Option<(u32, u32)>,
        failed: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.visible
            || self.closing
            || !self.image_loader_enabled
            || self.current_image_path().as_deref() != Some(path)
        {
            return;
        }
        let mut changed = false;
        if self.image_load_failed != failed {
            self.image_load_failed = failed;
            changed = true;
        }
        if let Some(dimensions) = dimensions.filter(|(width, height)| *width > 0 && *height > 0)
            && self.loaded_image_dimensions != Some(dimensions)
        {
            self.loaded_image_dimensions = Some(dimensions);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn render_retry_control(&self, path: String, cx: &Context<Self>) -> gpui::AnyElement {
        let locale = self.locale;
        let theme = self.theme;
        div()
            .id("message-image-retry")
            .px(px(8.))
            .py(px(5.))
            .rounded(px(4.))
            .bg(rgb(theme.surface2))
            .text_size(px(11.))
            .text_color(rgb(theme.text))
            .cursor_pointer()
            .child(tr(locale, "message-content.retry", "Tentar novamente"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.retry_image(path.clone(), cx);
            }))
            .into_any_element()
    }

    fn retry_image(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.visible
            || self.closing
            || self.current_image_path().as_deref() != Some(path.as_str())
        {
            return;
        }
        if is_gif_path(&path) {
            self.gif_path = None;
            self.load_gif(path, cx);
            cx.notify();
            return;
        }
        self.image_loader_generation = self.image_loader_generation.wrapping_add(1);
        let generation = self.image_loader_generation;
        let resource = image_resource(&path);
        self.image_loader_enabled = false;
        self.image_load_failed = false;
        cx.notify();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if !view.visible
                        || view.closing
                        || view.image_loader_generation != generation
                        || view.current_image_path().as_deref() != Some(path.as_str())
                    {
                        return;
                    }
                    if let Some(resource) = &resource {
                        cx.remove_asset::<gpui::ImgResourceLoader>(resource);
                    }
                    view.image_loader_enabled = true;
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn toggle_gif_playback(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.closing || self.gif_frames.len() < 2 {
            return;
        }
        self.gif_playing = !self.gif_playing;
        if self.gif_playing {
            self.start_gif_clock(cx);
        } else {
            self.gif_clock = None;
        }
        cx.notify();
    }

    fn start_gif_clock(&mut self, cx: &mut Context<Self>) {
        let mut delay = self.gif_frames[self.gif_frame_index].delay;
        self.gif_clock = Some(cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                loop {
                    cx.background_executor().timer(delay).await;
                    let Ok(next_delay) = view.update(cx, |view, cx| {
                        view.gif_frame_index = (view.gif_frame_index + 1) % view.gif_frames.len();
                        cx.notify();
                        view.gif_frames[view.gif_frame_index].delay
                    }) else {
                        break;
                    };
                    delay = next_delay;
                }
            },
        ));
    }

    fn toggle_audio_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(audio) = self.audio.as_ref() {
            let should_play = !audio.is_playing();
            audio.set_playing(should_play);
            self.audio_position_ms = audio.position_ms();
            if should_play {
                self.start_audio_clock(self.audio_generation, cx);
            }
            cx.notify();
            return;
        }
        let Some(path) = self.audio_path.clone() else {
            return;
        };
        if self.audio_loading {
            return;
        }
        self.audio_generation = self.audio_generation.wrapping_add(1);
        let generation = self.audio_generation;
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.audio_load_cancel = Some(CancelOnDrop(cancel_flag.clone()));
        self.audio_loading = true;
        self.audio_error = None;
        self.audio_position_ms = 0;
        cx.notify();

        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        resolve_media_path(&path)
                            .and_then(|path| create_audio_playback(path, cancel_flag))
                    })
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if !view.visible || view.closing || view.audio_generation != generation {
                        return;
                    }
                    view.audio_load_cancel = None;
                    view.audio_loading = false;
                    match result {
                        Ok(audio) => {
                            view.audio_duration_ms = audio.duration_ms();
                            view.audio = Some(audio);
                            view.start_audio_clock(generation, cx);
                        }
                        Err(error) => view.audio_error = Some(error),
                    }
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn start_audio_clock(&mut self, generation: u64, cx: &mut Context<Self>) {
        self.audio_clock_generation = self.audio_clock_generation.wrapping_add(1);
        let clock_generation = self.audio_clock_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_polling = view
                    .update(cx, |view, cx| {
                        if !view.visible
                            || view.audio_generation != generation
                            || view.audio_clock_generation != clock_generation
                        {
                            return false;
                        }
                        let Some(audio) = &view.audio else {
                            return view.audio_loading;
                        };
                        view.audio_position_ms = audio.position_ms();
                        let playing = audio.is_playing();
                        cx.notify();
                        playing
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            },
        )
        .detach();
    }

    fn stop_audio_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(audio) = &self.audio {
            audio.set_playing(false);
            audio.seek_ms(0);
        }
        self.audio_position_ms = 0;
        cx.notify();
    }

    fn seek_audio_playback(&mut self, position_ms: u64, cx: &mut Context<Self>) {
        if let Some(audio) = &self.audio {
            audio.seek_ms(position_ms.min(audio.duration_ms()));
            self.audio_position_ms = audio.position_ms();
            cx.notify();
        }
    }

    fn seek_audio_from_pointer(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = window.bounds();
        let modal_left = f32::from(bounds.origin.x)
            + ((f32::from(bounds.size.width) - 880.0) / 2.0).max(0.0)
            + 18.0;
        let track_left = modal_left + 34.0 + 10.0;
        let fraction = ((f32::from(position.x) - track_left) / 480.0).clamp(0.0, 1.0);
        if self.video_path.is_some() {
            self.seek_video_playback((self.video_duration_ms as f32 * fraction) as u64, cx);
        } else {
            self.seek_audio_playback((self.audio_duration_ms as f32 * fraction) as u64, cx);
        }
    }

    fn toggle_video_playback(&mut self, cx: &mut Context<Self>) {
        if self.video_loading || self.video_player.is_none() {
            return;
        }
        self.video_playing = !self.video_playing;
        if self.video_playing {
            if self.video_duration_ms > 0 && self.video_position_ms >= self.video_duration_ms {
                self.video_position_ms = 0;
                if let Some(player) = &self.video_player {
                    let epoch = player.seek_ms(0);
                    self.spawn_video_seek_refresh(epoch, cx);
                }
            }
            if let Some(audio) = &self.audio {
                if self.video_position_ms > 0 || audio.position_ms() != 0 {
                    audio.seek_ms(self.video_position_ms);
                }
                audio.set_playing(true);
            }
            self.start_video_clock(cx);
        } else if let Some(audio) = &self.audio {
            audio.set_playing(false);
        }
        cx.notify();
    }

    fn start_video_clock(&mut self, cx: &mut Context<Self>) {
        self.video_clock_generation = self.video_clock_generation.wrapping_add(1);
        let generation = self.video_generation;
        let clock_generation = self.video_clock_generation;
        let mut last_tick = Instant::now();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_playing = view
                    .update(cx, |view, cx| {
                        if !view.visible
                            || view.closing
                            || view.video_generation != generation
                            || view.video_clock_generation != clock_generation
                            || !view.video_playing
                            || view.video_player.is_none()
                        {
                            return false;
                        }
                        let tick_elapsed_ms = last_tick.elapsed().as_millis() as u64;
                        last_tick = Instant::now();
                        let audio_position_ms = view
                            .audio
                            .as_ref()
                            .filter(|audio| audio.is_playing())
                            .map(AudioPlayback::position_ms);
                        view.video_position_ms = audio_position_ms
                            .unwrap_or_else(|| {
                                view.video_position_ms.saturating_add(tick_elapsed_ms)
                            })
                            .min(view.video_duration_ms);
                        let mut next_frame = None;
                        let mut stream_error = None;
                        let mut reached_eof = false;
                        if let Some(player) = &view.video_player {
                            next_frame = player
                                .advance_to(view.video_position_ms)
                                .and_then(decoded_video_frame_to_ui);
                            stream_error = player.take_error();
                            reached_eof = player.is_eof() && !player.has_queued_frames();
                        }
                        if let Some(frame) = next_frame {
                            view.set_video_current_frame(Some(frame), cx);
                        }
                        if let Some(error) = stream_error {
                            view.video_error = Some(error);
                            view.video_playing = false;
                            if let Some(audio) = &view.audio {
                                audio.set_playing(false);
                            }
                        } else if view.video_duration_ms > 0
                            && view.video_position_ms >= view.video_duration_ms
                            && (reached_eof
                                || view.audio.as_ref().is_none_or(|audio| !audio.is_playing()))
                        {
                            view.video_playing = false;
                            if let Some(audio) = &view.audio {
                                audio.set_playing(false);
                            }
                        }
                        cx.notify();
                        view.video_playing
                    })
                    .unwrap_or(false);
                if !keep_playing {
                    break;
                }
            },
        )
        .detach();
    }

    fn stop_video_playback(&mut self, cx: &mut Context<Self>) {
        self.video_playing = false;
        self.video_clock_generation = self.video_clock_generation.wrapping_add(1);
        self.video_position_ms = 0;
        if let Some(player) = &self.video_player {
            let epoch = player.seek_ms(0);
            self.spawn_video_seek_refresh(epoch, cx);
        }
        if let Some(audio) = &self.audio {
            audio.set_playing(false);
            audio.seek_ms(0);
        }
        cx.notify();
    }

    fn seek_video_playback(&mut self, position_ms: u64, cx: &mut Context<Self>) {
        self.video_position_ms = position_ms.min(self.video_duration_ms);
        if let Some(player) = &self.video_player {
            let epoch = player.seek_ms(self.video_position_ms);
            if !self.video_playing {
                self.spawn_video_seek_refresh(epoch, cx);
            }
        }
        if let Some(audio) = &self.audio {
            audio.seek_ms(self.video_position_ms);
            if self.video_playing {
                audio.set_playing(self.video_position_ms < audio.duration_ms());
            }
        }
        if self.video_playing {
            self.start_video_clock(cx);
        }
        cx.notify();
    }

    fn spawn_video_seek_refresh(&mut self, epoch: u64, cx: &mut Context<Self>) {
        let Some(player) = &self.video_player else {
            return;
        };
        self.video_seek_generation = self.video_seek_generation.wrapping_add(1);
        let generation = self.video_generation;
        let seek_generation = self.video_seek_generation;
        let wait_for_frame = player.wait_for_seek_frame_task(epoch);
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let frame = cx
                    .background_executor()
                    .spawn(async move { wait_for_frame().and_then(decoded_video_frame_to_ui) })
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if !view.visible
                        || view.closing
                        || view.video_generation != generation
                        || view.video_seek_generation != seek_generation
                    {
                        if let Some(frame) = frame {
                            cx.drop_image(frame.image, None);
                        }
                        return;
                    }
                    if let Some(frame) = frame {
                        view.set_video_current_frame(Some(frame), cx);
                        cx.notify();
                    }
                });
            },
        )
        .detach();
    }
}

impl Focusable for MessageAttachmentPreviewDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle
            .as_ref()
            .expect("attachment preview focus handle is initialized during render")
            .clone()
    }
}

impl Render for MessageAttachmentPreviewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.chat.message_attachment_preview_dialog.MessageAttachmentPreviewDialog",
        );
        if self.window_close.is_none() {
            let window_id = window.window_handle().window_id();
            let dialog = cx.weak_entity();
            self.window_close = Some(cx.on_window_closed(move |cx, closed_id| {
                if closed_id == window_id {
                    let _ = dialog.update(cx, |dialog, cx| {
                        dialog.window_close = None;
                        dialog.dismiss(cx);
                    });
                }
            }));
        }
        if !self.visible {
            return div().into_any_element();
        }

        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if !self.was_visible && !self.closing {
            self.was_visible = true;
            window.focus(&focus_handle, cx);
        }
        let transition_generation = self.transition_generation;
        let closing = self.closing;

        let theme = self.theme;
        let locale = self.locale;
        let Some(request) = self.request.clone() else {
            return div().into_any_element();
        };
        let (
            name,
            path,
            is_image,
            is_pdf,
            is_error,
            content_type,
            playable,
            gallery,
            image_dimensions,
        ) = match request {
            MessageAttachmentPreviewRequest::Image {
                name,
                path,
                gallery,
                image_dimensions,
                ..
            } => (
                name,
                path,
                true,
                false,
                false,
                String::new(),
                false,
                gallery,
                image_dimensions,
            ),
            MessageAttachmentPreviewRequest::Pdf { name, path } => (
                name,
                path,
                false,
                true,
                false,
                String::new(),
                false,
                Vec::new(),
                Vec::new(),
            ),
            MessageAttachmentPreviewRequest::ReferenceError { name } => (
                name,
                String::new(),
                false,
                false,
                true,
                String::new(),
                false,
                Vec::new(),
                Vec::new(),
            ),
            MessageAttachmentPreviewRequest::Media {
                name,
                content_type,
                path,
                playable,
            } => (
                name,
                path,
                false,
                false,
                false,
                content_type,
                playable,
                Vec::new(),
                Vec::new(),
            ),
        };

        let close_header = cx.listener(|this, _, _, cx| this.close(cx));
        let title = if name.trim().is_empty() {
            tr(
                locale,
                "message-content.attachment",
                "Arquivo compartilhado",
            )
        } else {
            name.clone().into()
        };

        let content = if is_error {
            div()
                .flex_1()
                .min_h(px(220.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .rounded(px(6.))
                .bg(rgb(theme.surface2))
                .child(fluent_icon("ErrorCircleRegular", "brand", 28.))
                .child(
                    div()
                        .max_w(px(460.))
                        .text_size(px(12.))
                        .text_color(rgb(theme.danger))
                        .text_center()
                        .child(tr(
                            locale,
                            "message-content.openFileFailed",
                            "Não foi possível abrir este arquivo compartilhado.",
                        )),
                )
                .into_any_element()
        } else if is_image {
            let active_index = self.image_index.min(gallery.len().saturating_sub(1));
            let active_path = if gallery.is_empty() {
                path.clone()
            } else {
                gallery[active_index].clone()
            };
            let zoom = self.zoom;
            let pan_x = self.pan_x;
            let pan_y = self.pan_y;
            let gif_image = self
                .gif_frames
                .get(self.gif_frame_index)
                .map(|frame| frame.image.clone());
            let gif_loading = self.gif_loading && self.gif_path.as_deref() == Some(&active_path);
            let gif_error =
                self.gif_error.is_some() && self.gif_path.as_deref() == Some(&active_path);
            let gif_playing = self.gif_playing;
            let window_width = window.bounds().size.width / px(1.);
            let window_height = window.bounds().size.height / px(1.);
            let image_area_width = (window_width - 128.).max(1.);
            let image_area_height = (window_height - 164.).max(1.);
            let source_rect = match &self.request {
                Some(MessageAttachmentPreviewRequest::Image { source_rect, .. }) => *source_rect,
                _ => None,
            };
            let (tile_width, tile_height) = source_rect
                .map(|rect| (rect.width, rect.height))
                .unwrap_or((image_area_width as u32, image_area_height as u32));
            let (metadata_width, metadata_height) = image_dimensions
                .get(active_index)
                .copied()
                .unwrap_or_default();
            let (loaded_width, loaded_height) = self.loaded_image_dimensions.unwrap_or_default();
            let natural_width = if metadata_width > 0 {
                metadata_width
            } else if loaded_width > 0 {
                loaded_width
            } else {
                tile_width
            };
            let natural_height = if metadata_height > 0 {
                metadata_height
            } else if loaded_height > 0 {
                loaded_height
            } else {
                tile_height
            };
            let fit_scale = if natural_width > 0 && natural_height > 0 {
                1.0f32
                    .min(image_area_width / natural_width as f32)
                    .min(image_area_height / natural_height as f32)
            } else {
                1.0
            };
            let image_width = (natural_width as f32 * fit_scale * zoom).max(1.);
            let image_height = (natural_height as f32 * fit_scale * zoom).max(1.);
            let frame_target = ImageFrameRect {
                // Qt's fitX/fitY include imageArea's margin even though imageFrame
                // is already a child of imageArea. Keep that destination offset too.
                x: 64. + (image_area_width - image_width) / 2. + pan_x,
                y: 72. + (image_area_height - image_height) / 2. + pan_y,
                width: image_width,
                height: image_height,
            };
            let frame_source = source_rect
                .map(|rect| ImageFrameRect::from_source_rect(rect))
                .unwrap_or(frame_target);
            let image_load_failed = self.image_load_failed;
            let image_loader_enabled = self.image_loader_enabled;
            let image_view = cx.entity().downgrade();
            let frame_content = if active_path.trim().is_empty() {
                div()
                    .text_size(px(13.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        locale,
                        "message-content.imageUnavailable",
                        "Imagem indisponível.",
                    ))
                    .into_any_element()
            } else if is_gif_path(&active_path) {
                if gif_loading {
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "message-content.gifLoading", "Carregando GIF…"))
                        .into_any_element()
                } else if let Some(image) = gif_image {
                    img(image)
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                } else if gif_error {
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(rgb(theme.danger))
                        .child(tr(
                            locale,
                            "message-content.gifUnavailable",
                            "GIF indisponível.",
                        ))
                        .child(self.render_retry_control(active_path.clone(), cx))
                        .into_any_element()
                } else {
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "message-content.gifLoading", "Carregando GIF…"))
                        .into_any_element()
                }
            } else if image_load_failed {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .size_full()
                    .text_size(px(13.))
                    .text_color(rgb(theme.text))
                    .child(tr(
                        locale,
                        "message-image-viewer.loadFailed",
                        "Não foi possível carregar a imagem.",
                    ))
                    .child(self.render_retry_control(active_path.clone(), cx))
                    .into_any_element()
            } else if !image_loader_enabled {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(18.))
                    .text_color(rgb(theme.muted))
                    .child("…")
                    .into_any_element()
            } else {
                img(image_source_with_status(&active_path, image_view))
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .with_loading(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(18.))
                            .text_color(rgb(theme.muted))
                            .child("…")
                            .into_any_element()
                    })
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .text_color(rgb(theme.danger))
                            .child(tr(
                                locale,
                                "message-image-viewer.loadFailed",
                                "Não foi possível carregar a imagem.",
                            ))
                            .into_any_element()
                    })
                    .into_any_element()
            };
            let image_frame = div()
                .absolute()
                .left(px(frame_target.x))
                .top(px(frame_target.y))
                .w(px(frame_target.width))
                .h(px(frame_target.height))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(frame_content)
                .id("message-attachment-preview-image-frame")
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .with_animation(
                    (
                        "message-attachment-preview-image-frame",
                        transition_generation,
                    ),
                    Animation::new(Duration::from_millis(if closing { 200 } else { 230 }))
                        .with_easing(move |progress| {
                            if closing {
                                progress.powi(3)
                            } else {
                                1.0 - (1.0 - progress).powi(3)
                            }
                        }),
                    move |element, progress| {
                        // GPUI 0.3.0 has no public subtree scale transform; interpolate bounds
                        // to keep hit testing aligned, then swap in a native transform if added.
                        let (from, to) = if closing {
                            (frame_target, frame_source)
                        } else {
                            (frame_source, frame_target)
                        };
                        element
                            .absolute()
                            .left(px(from.x + (to.x - from.x) * progress))
                            .top(px(from.y + (to.y - from.y) * progress))
                            .w(px(from.width + (to.width - from.width) * progress))
                            .h(px(from.height + (to.height - from.height) * progress))
                    },
                );
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(340.))
                .gap(px(0.))
                .pb(px(22.))
                .id("message-attachment-preview-image-backdrop")
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(280.))
                        .w_full()
                        .mx(px(64.))
                        .mt(px(72.))
                        .mb(px(36.))
                        .rounded(px(5.))
                        .bg(rgb(theme.color_rgb("attachmentViewerSurface")))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                                if this.zoom > 1.0 {
                                    this.drag_anchor = Some((
                                        event.position.x / px(1.),
                                        event.position.y / px(1.),
                                        this.pan_x,
                                        this.pan_y,
                                    ));
                                }
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                            if !event.dragging() || this.zoom <= 1.0 {
                                return;
                            }
                            let Some((start_x, start_y, pan_x, pan_y)) = this.drag_anchor else {
                                return;
                            };
                            this.pan_x = pan_x + event.position.x / px(1.) - start_x;
                            this.pan_y = pan_y + event.position.y / px(1.) - start_y;
                            cx.notify();
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.drag_anchor = None;
                                cx.notify();
                            }),
                        )
                        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                            let delta = event.delta.pixel_delta(px(1.)).y;
                            cx.stop_propagation();
                            this.zoom_by(if delta < px(0.) { 0.25 } else { -0.25 }, cx);
                        }))
                        .child(image_frame),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .id("message-image-zoom-out")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .opacity(if zoom > 1.0 { 1.0 } else { 0.45 })
                                .when(zoom > 1.0, |element| element.cursor_pointer())
                                .child("−")
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(
                                                locale,
                                                "message-image-viewer.zoomOut",
                                                "Reduzir zoom",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.zoom > 1.0 {
                                        this.zoom_by(-0.25, cx);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .min_w(px(42.))
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted))
                                .text_center()
                                .child(format!("{}%", (zoom * 100.0).round() as u32)),
                        )
                        .child(
                            div()
                                .id("message-image-zoom-in")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .opacity(if zoom < 4.0 { 1.0 } else { 0.45 })
                                .when(zoom < 4.0, |element| element.cursor_pointer())
                                .child("+")
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(
                                                locale,
                                                "message-image-viewer.zoomIn",
                                                "Ampliar zoom",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.zoom < 4.0 {
                                        this.zoom_by(0.25, cx);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("message-image-zoom-reset")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(10.))
                                .child("1:1")
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(
                                                locale,
                                                "message-image-viewer.resetZoom",
                                                "Redefinir zoom",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.zoom = 1.0;
                                    this.pan_x = 0.;
                                    this.pan_y = 0.;
                                    cx.notify();
                                })),
                        )
                        .when(is_gif_path(&active_path), |element| {
                            element.child(
                                div()
                                    .id("message-image-gif-play-pause")
                                    .px(px(9.))
                                    .py(px(5.))
                                    .rounded(px(5.))
                                    .bg(rgb(theme.surface2))
                                    .cursor_pointer()
                                    .child(if gif_playing { "Ⅱ" } else { "▶" })
                                    .tooltip(move |_, cx| {
                                        let (key, fallback) = if gif_playing {
                                            ("message-content.pauseAnimation", "Pausar animação")
                                        } else {
                                            ("message-content.resumeAnimation", "Retomar animação")
                                        };
                                        cx.new(|_| {
                                            StyledToolTip::new(theme, tr(locale, key, fallback))
                                        })
                                        .into()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_gif_playback(cx);
                                    })),
                            )
                        })
                        .child(
                            div()
                                .id("message-image-download")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .cursor_pointer()
                                .child(fluent_icon("ArrowDownloadRegular", "muted", 16.))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(
                                                locale,
                                                "message-image-viewer.download",
                                                "Baixar imagem",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.emit(MessageAttachmentPreviewDialogIntent::Download {
                                        name: name.clone(),
                                        path: active_path.clone(),
                                    });
                                    cx.notify();
                                })),
                        )
                        .h(px(42.))
                        .px(px(8.))
                        .gap(px(4.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(theme.color_rgb("attachmentViewerBorder")))
                        .bg(theme.color("attachmentViewerControl")),
                )
                .when(gallery.len() > 1, |element| {
                    element.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom(px(70.))
                            .flex()
                            .justify_center()
                            .text_size(px(12.))
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .child(
                                tr(locale, "message-image-viewer.counter", "{index} de {total}")
                                    .to_string()
                                    .replace("{index}", &(active_index + 1).to_string())
                                    .replace("{total}", &gallery.len().to_string()),
                            ),
                    )
                })
                .child(
                    div()
                        .id("message-image-viewer-close")
                        .absolute()
                        .top(px(22.))
                        .right(px(22.))
                        .size(px(42.))
                        .rounded_full()
                        .bg(theme.color("attachmentViewerControl"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(theme.color_rgb("textOnAccent")))
                        .child(fluent_icon("DismissRegular", "light", 20.))
                        .cursor_pointer()
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    theme,
                                    tr(locale, "message-image-viewer.close", "Fechar visualização"),
                                )
                            })
                            .into()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.close(cx);
                        })),
                )
                .when(gallery.len() > 1, |element| {
                    let vertical_position =
                        (window.bounds().size.height / px(1.) * 0.5 - 23.).max(22.);
                    element
                        .child(
                            div()
                                .id("message-image-previous")
                                .absolute()
                                .left(px(22.))
                                .top(px(vertical_position))
                                .size(px(46.))
                                .rounded_full()
                                .bg(theme.color("attachmentViewerControl"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(theme.color_rgb("textOnAccent")))
                                .child(fluent_icon("ChevronLeftRegular", "light", 24.))
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(
                                                locale,
                                                "message-image-viewer.previous",
                                                "Imagem anterior",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate_image(-1, cx);
                                })),
                        )
                        .child(
                            div()
                                .id("message-image-next")
                                .absolute()
                                .right(px(22.))
                                .top(px(vertical_position))
                                .size(px(46.))
                                .rounded_full()
                                .bg(theme.color("attachmentViewerControl"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(theme.color_rgb("textOnAccent")))
                                .child(fluent_icon("ChevronRightRegular", "light", 24.))
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(
                                                locale,
                                                "message-image-viewer.next",
                                                "Próxima imagem",
                                            ),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate_image(1, cx);
                                })),
                        )
                })
                .into_any_element()
        } else if is_pdf {
            let zoom = format!("{}%", (self.zoom * 100.0).round() as u32);
            let status = if self.pdf_loading {
                tr(locale, "message-content.pdfLoading", "Carregando PDF…")
            } else if self.pdf_error.is_some() {
                tr(
                    locale,
                    "message-content.pdfLoadFailed",
                    "Não foi possível abrir o PDF.",
                )
            } else if !self.pdf_pages.is_empty() {
                let count = self.pdf_pages.len().to_string();
                tr_args(
                    locale,
                    "message-content.pdfPages",
                    "{count} páginas",
                    [("count", count.as_str())],
                )
            } else {
                tr(locale, "message-content.pdfEmpty", "PDF sem páginas.")
            };
            let pdf_error = self.pdf_error.is_some();
            let pdf_loading = self.pdf_loading;
            let zoom_factor = self.zoom;
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(rgb(theme.muted))
                                .child(status),
                        )
                        .child(
                            div()
                                .id("message-attachment-pdf-zoom-out")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(15.))
                                .cursor_pointer()
                                .child("−")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.zoom = (this.zoom - 0.1).max(0.5);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .min_w(px(44.))
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted))
                                .text_center()
                                .child(zoom),
                        )
                        .child(
                            div()
                                .id("message-attachment-pdf-zoom-in")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(15.))
                                .cursor_pointer()
                                .child("+")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.zoom = (this.zoom + 0.1).min(2.5);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("message-attachment-pdf-download")
                                .size(px(32.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(fluent_icon("ArrowDownloadRegular", "muted", 16.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.emit(MessageAttachmentPreviewDialogIntent::Download {
                                        name: name.clone(),
                                        path: path.clone(),
                                    });
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("message-attachment-pdf-pages")
                        .flex_1()
                        .min_h(px(340.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(rgb(theme.surface2))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(12.))
                        .p(px(12.))
                        .overflow_y_scroll()
                        .when(pdf_loading, |element| {
                            element.child(
                                div()
                                    .py(px(40.))
                                    .text_size(px(13.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        locale,
                                        "message-content.pdfLoading",
                                        "Carregando PDF…",
                                    )),
                            )
                        })
                        .when(pdf_error, |element| {
                            element.child(
                                div()
                                    .py(px(40.))
                                    .text_size(px(13.))
                                    .text_color(rgb(theme.danger))
                                    .child(tr(
                                        locale,
                                        "message-content.pdfLoadFailed",
                                        "Não foi possível abrir o PDF.",
                                    )),
                            )
                        })
                        .children(self.pdf_pages.iter().map(|page| {
                            div().flex().justify_center().w_full().child(
                                img(page.image.clone())
                                    .w(px(page.width as f32 * zoom_factor))
                                    .h(px(page.height as f32 * zoom_factor)),
                            )
                        })),
                )
                .into_any_element()
        } else {
            let is_audio = content_type.starts_with("audio/");
            let is_video = content_type.starts_with("video/");
            let local_audio = is_audio && playable && self.audio_path.is_some();
            let local_video = is_video && playable && self.video_path.is_some();
            let video_frame = self.video_current_frame.clone();
            let has_video_frame = video_frame.is_some();
            let video_audio_error = self.video_audio_error.clone();
            let media_unavailable = if is_video && self.video_loading {
                tr(locale, "message-content.videoLoading", "Carregando vídeo…").to_string()
            } else if is_video && self.video_error.is_some() {
                self.video_error.clone().unwrap_or_else(|| {
                    tr(
                        locale,
                        "message-content.videoLoadFailed",
                        "Não foi possível reproduzir este vídeo.",
                    )
                    .to_string()
                })
            } else if is_video && self.video_audio_error.is_some() {
                let error = self.video_audio_error.as_deref().unwrap_or_default();
                tr_args(
                    locale,
                    "message-content.videoAudioUnavailable",
                    "Vídeo pronto; o áudio não pôde ser reproduzido: {error}",
                    [("error", error)],
                )
                .to_string()
            } else if is_video && local_video {
                tr(
                    locale,
                    "message-content.videoReady",
                    "Vídeo pronto para reprodução.",
                )
                .to_string()
            } else if is_audio && self.audio_loading {
                tr(locale, "message-content.audioLoading", "Carregando áudio…").to_string()
            } else if is_audio && self.audio_error.is_some() {
                self.audio_error.clone().unwrap_or_else(|| {
                    tr(
                        locale,
                        "message-content.audioLoadFailed",
                        "Não foi possível reproduzir este áudio.",
                    )
                    .to_string()
                })
            } else if is_audio && self.audio.is_some() {
                tr(
                    locale,
                    "message-content.audioReady",
                    "Áudio pronto para reprodução.",
                )
                .to_string()
            } else if local_audio {
                tr(
                    locale,
                    "message-content.audioReady",
                    "Pressione play para reproduzir o áudio.",
                )
                .to_string()
            } else if local_video && video_frame.is_none() {
                tr(locale, "message-content.videoLoading", "Carregando vídeo…").to_string()
            } else if playable {
                tr(
                    locale,
                    "message-content.mediaDecoderUnavailable",
                    "Este formato de mídia não é compatível nesta versão.",
                )
                .to_string()
            } else {
                tr(
                    locale,
                    "message-content.mediaUnavailable",
                    "Prévia de mídia indisponível.",
                )
                .to_string()
            };
            let audio_is_playing = self.audio.as_ref().is_some_and(AudioPlayback::is_playing);
            let media_is_playing = if is_video {
                self.video_playing
            } else {
                audio_is_playing
            };
            let media_position_ms = if is_video {
                self.video_position_ms
            } else {
                self.audio_position_ms
            };
            let media_duration_ms = if is_video {
                self.video_duration_ms
            } else {
                self.audio_duration_ms
            };
            let local_media = local_audio || local_video;
            let play_label = if (is_audio && self.audio_loading) || (is_video && self.video_loading)
            {
                "…"
            } else if media_is_playing {
                "Ⅱ"
            } else {
                "▶"
            };
            let progress = if media_duration_ms > 0 {
                (media_position_ms as f32 / media_duration_ms as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(280.))
                        .rounded(px(6.))
                        .bg(rgb(theme.color_rgb("attachmentViewerSurface")))
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .gap(px(12.))
                        .when(!is_video || video_frame.is_none(), |element| {
                            element.child(fluent_icon(
                                if is_video {
                                    "Video20Filled"
                                } else {
                                    "Speaker2Regular"
                                },
                                "muted",
                                34.,
                            ))
                        })
                        .when_some(video_frame, |element, frame| {
                            element.child(
                                img(frame.image)
                                    .w(px(800.))
                                    .h(px(450.))
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                        .when(!is_video || !has_video_frame, |element| {
                            element.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .text_center()
                                    .child(media_unavailable),
                            )
                        }),
                )
                .when_some(video_audio_error, |element, error| {
                    element.child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.danger))
                            .child(tr_args(
                                locale,
                                "message-content.videoAudioError",
                                "Áudio do vídeo indisponível: {error}",
                                [("error", error.as_str())],
                            )),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .id("message-attachment-media-play-pause")
                                .size(px(34.))
                                .rounded_full()
                                .bg(rgb(theme.surface2))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(13.))
                                .text_color(rgb(if local_media { theme.text } else { theme.muted }))
                                .child(play_label)
                                .when(local_audio, |element| {
                                    element.cursor_pointer().on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.toggle_audio_playback(cx);
                                        },
                                    ))
                                })
                                .when(local_video, |element| {
                                    element.cursor_pointer().on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.toggle_video_playback(cx);
                                        },
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .id("message-attachment-media-position")
                                .w(px(480.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(rgb(theme.line))
                                .child(
                                    div()
                                        .w(px(480. * progress))
                                        .h(px(6.))
                                        .rounded_full()
                                        .bg(rgb(theme.brand)),
                                )
                                .when(local_media, |element| {
                                    element.on_mouse_move(cx.listener(
                                        |this, event: &gpui::MouseMoveEvent, window, cx| {
                                            if event.dragging() {
                                                this.seek_audio_from_pointer(
                                                    event.position,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        },
                                    ))
                                })
                                .when(local_media, |element| {
                                    element.cursor_pointer().on_click(cx.listener(
                                        |this, event: &gpui::ClickEvent, window, cx| {
                                            let Some(position) = event.mouse_position() else {
                                                return;
                                            };
                                            this.seek_audio_from_pointer(position, window, cx);
                                        },
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .min_w(px(88.))
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted))
                                .child(format!(
                                    "{} / {}",
                                    format_audio_time(media_position_ms),
                                    format_audio_time(media_duration_ms),
                                )),
                        )
                        .child(
                            div()
                                .id("message-attachment-media-stop")
                                .px(px(9.))
                                .py(px(6.))
                                .rounded(px(5.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted))
                                .child(tr(locale, "message-content.stop", "Parar"))
                                .when(local_media, |element| {
                                    element.cursor_pointer().on_click(cx.listener(
                                        |this, _, _, cx| {
                                            if this.video_path.is_some() {
                                                this.stop_video_playback(cx);
                                            } else {
                                                this.stop_audio_playback(cx);
                                            }
                                        },
                                    ))
                                }),
                        ),
                )
                .into_any_element()
        };

        let window_width = window.bounds().size.width / px(1.);
        let window_height = window.bounds().size.height / px(1.);
        let panel_width = if is_image {
            window_width
        } else if is_pdf {
            (window_width * 0.9).min(1100.)
        } else {
            (window_width * 0.85).min(880.)
        };
        let panel_height = if is_image {
            window_height
        } else if is_pdf {
            (window_height * 0.9).min(760.)
        } else {
            (window_height * 0.82).min(560.)
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(16.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme.text))
                    .child(title),
            )
            .child(
                div()
                    .id("message-attachment-preview-close")
                    .size(px(30.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(18.))
                    .text_color(rgb(theme.muted))
                    .child("×")
                    .cursor_pointer()
                    .on_click(close_header),
            );
        let panel = div()
            .flex()
            .flex_col()
            .w(px(panel_width))
            .max_w(px(if is_image { window_width } else { 1100. }))
            .h(px(panel_height))
            .max_h(px(if is_image { window_height } else { 760. }))
            .p(px(if is_image { 0. } else { 18. }))
            .gap(px(if is_image { 0. } else { 12. }))
            .rounded(px(if is_image { 0. } else { 8. }))
            .border_1()
            .border_color(rgb(if is_image {
                0x08080a
            } else {
                crate::ui::shared::modal_border_color(theme)
            }))
            .bg(if is_image {
                rgb(theme.color_rgb("attachmentViewerSurface"))
            } else {
                crate::ui::shared::modal_surface_color(theme)
            })
            .when(!is_image, |element| {
                element.shadow(crate::ui::shared::modal_shadow(theme))
            })
            .when(!is_image, |element| element.child(header))
            .child(content);
        let overlay = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .track_focus(&focus_handle)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                let key_char = event.keystroke.key_char.as_deref();
                if key == "escape" {
                    this.close(cx);
                } else if key == "left" && this.request.as_ref().is_some_and(|request| matches!(request, MessageAttachmentPreviewRequest::Image { gallery, .. } if gallery.len() > 1)) {
                    this.navigate_image(-1, cx);
                } else if key == "right" && this.request.as_ref().is_some_and(|request| matches!(request, MessageAttachmentPreviewRequest::Image { gallery, .. } if gallery.len() > 1)) {
                    this.navigate_image(1, cx);
                } else if (key == "plus" || key == "+" || key_char == Some("+"))
                    && this.request.as_ref().is_some_and(|request| matches!(request, MessageAttachmentPreviewRequest::Image { .. }))
                {
                    this.zoom_by(0.25, cx);
                } else if (key == "minus" || key == "-" || key_char == Some("-"))
                    && this.request.as_ref().is_some_and(|request| matches!(request, MessageAttachmentPreviewRequest::Image { .. }))
                {
                    this.zoom_by(-0.25, cx);
                }
            }))
            .child(panel);
        overlay.into_any_element()
    }
}

fn image_source(source: &str) -> ImageSource {
    if let Ok(url) = url::Url::parse(source)
        && url.scheme() == "file"
        && let Ok(path) = url.to_file_path()
    {
        return ImageSource::from(path);
    }
    if PathBuf::from(source).is_absolute() {
        ImageSource::from(PathBuf::from(source))
    } else {
        ImageSource::from(source.to_owned())
    }
}

fn image_resource(source: &str) -> Option<gpui::Resource> {
    match image_source(source) {
        ImageSource::Resource(resource) => Some(resource),
        _ => None,
    }
}

fn image_source_with_status(
    source: &str,
    viewer: gpui::WeakEntity<MessageAttachmentPreviewDialog>,
) -> ImageSource {
    let Some(resource) = image_resource(source) else {
        return image_source(source);
    };
    let source = source.to_owned();
    ImageSource::from(move |window: &mut Window, cx: &mut gpui::App| {
        let image = window.use_asset::<gpui::ImgResourceLoader>(&resource, cx);
        if let Some(result) = image.as_ref() {
            let dimensions = result.as_ref().ok().map(render_image_dimensions);
            let failed = result.is_err();
            let _ = viewer.update(cx, |viewer, cx| {
                viewer.image_load_result(&source, dimensions, failed, cx);
            });
        }
        image
    })
}

fn render_image_dimensions(image: &Arc<gpui::RenderImage>) -> (u32, u32) {
    let size = image.size(0);
    (size.width.0.max(0) as u32, size.height.0.max(0) as u32)
}

fn format_audio_time(milliseconds: u64) -> String {
    let total_seconds = milliseconds / 1_000;
    format!("{:02}:{:02}", total_seconds / 60, total_seconds % 60)
}

fn is_gif_path(source: &str) -> bool {
    let path = url::Url::parse(source)
        .map(|url| url.path().to_owned())
        .unwrap_or_else(|_| source.split(['?', '#']).next().unwrap_or(source).to_owned());
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("gif"))
}
