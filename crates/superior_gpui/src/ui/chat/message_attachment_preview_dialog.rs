use self::media::{
    GifFrame, MediaLoad, PdfPage, decode_gif_frames, render_pdf_pages, trace_buffers,
};
use super::message_content_view::{MessageAttachmentPreviewRequest, MessageImageSourceRect};
use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, FocusHandle, Focusable, ImageSource, MouseButton, ObjectFit,
    Render, Subscription, Task, Window, div, img, prelude::*, px, rgb, rgba,
};
use serde_json::Value;
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use superiorteams_media_engine::{
    AudioPlaybackBufferPort, BufferedAudioPlaybackSessionPort, ManagedMediaSession,
    ManagedMediaSessionPort, NativeMediaEngine,
};

mod media;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageAttachmentPreviewDialogIntent {
    Download { name: String, path: String },
}

type IntentHandler = Rc<dyn Fn(MessageAttachmentPreviewDialogIntent)>;

/// Modal preview shell for message attachments.
///
/// PDF pages, GIF frames, and local MP4/H.264 video are decoded on blocking
/// workers. Native media output and video decoding are provided by the local
/// media engine; unsupported containers and codecs return an explicit preview error.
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
    audio_loading: bool,
    audio_error: Option<String>,
    audio_position_ms: u64,
    audio_duration_ms: u64,
    video_generation: u64,
    video_clock_generation: u64,
    video_path: Option<String>,
    video_frames: Vec<VideoFrame>,
    video_frame_index: usize,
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

#[derive(Clone)]
struct VideoFrame {
    image: Arc<gpui::RenderImage>,
    timestamp_ms: u64,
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

struct AudioPlayback {
    position_frames: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    commands: mpsc::Sender<AudioPlaybackCommand>,
    worker: Option<thread::JoinHandle<()>>,
    duration_ms: u64,
    sample_rate: u32,
}

enum AudioPlaybackCommand {
    SetPlaying(bool),
    Seek(u64),
    Stop,
}

impl AudioPlayback {
    fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Acquire) && !self.finished.load(Ordering::Acquire)
    }

    fn position_ms(&self) -> u64 {
        let frames = self.position_frames.load(Ordering::Acquire);
        (frames as u128 * 1_000 / u128::from(self.sample_rate.max(1))) as u64
    }

    fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    fn set_playing(&self, playing: bool) {
        if playing && self.finished.load(Ordering::Acquire) {
            self.seek_ms(0);
        }
        self.playing.store(playing, Ordering::Release);
        let _ = self
            .commands
            .send(AudioPlaybackCommand::SetPlaying(playing));
    }

    fn seek_ms(&self, position_ms: u64) {
        let frames = (u128::from(position_ms) * u128::from(self.sample_rate) / 1_000)
            .min(u128::from(self.duration_ms) * u128::from(self.sample_rate) / 1_000)
            as u64;
        self.position_frames.store(frames, Ordering::Release);
        self.finished
            .store(position_ms >= self.duration_ms, Ordering::Release);
        let _ = self.commands.send(AudioPlaybackCommand::Seek(position_ms));
    }
}

impl Drop for AudioPlayback {
    fn drop(&mut self) {
        let _ = self.commands.send(AudioPlaybackCommand::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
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
            audio_loading: false,
            audio_error: None,
            audio_position_ms: 0,
            audio_duration_ms: 0,
            video_generation: 0,
            video_clock_generation: 0,
            video_path: None,
            video_frames: Vec::new(),
            video_frame_index: 0,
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
        self.audio_path = audio_path;
        self.audio = None;
        self.audio_loading = false;
        self.audio_error = None;
        self.audio_position_ms = 0;
        self.audio_duration_ms = 0;
        self.video_generation = self.video_generation.wrapping_add(1);
        self.video_clock_generation = self.video_clock_generation.wrapping_add(1);
        self.video_path = video_path.clone();
        self.video_frames.clear();
        self.video_frame_index = 0;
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
            cx.spawn(
                async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    let decode_path = path.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move { decode_mp4_video(&decode_path) })
                        .await;
                    let _ = view.update(cx, |view, cx| {
                        if view.video_generation != generation
                            || view.video_path.as_deref() != Some(path.as_str())
                        {
                            return;
                        }
                        view.video_loading = false;
                        match result {
                            Ok(mut decoded) => {
                                view.video_duration_ms = decoded.duration_ms;
                                view.video_frames = decoded.frames;
                                view.video_audio_error = decoded.audio_error;
                                if let Some(audio) = decoded.audio.take() {
                                    view.audio_duration_ms = audio.duration_ms();
                                    view.audio = Some(audio);
                                    if let Some(audio) = &view.audio {
                                        audio.set_playing(false);
                                    }
                                }
                                if view.video_frames.is_empty() {
                                    view.video_error =
                                        Some("Video has no decodable frames".to_owned());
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
        self.audio_path = None;
        self.audio = None;
        self.audio_loading = false;
        self.video_generation = self.video_generation.wrapping_add(1);
        self.video_clock_generation = self.video_clock_generation.wrapping_add(1);
        self.video_loading = false;
        self.video_playing = false;
        self.video_path = None;
        self.video_frames.clear();
        self.video_frame_index = 0;
        cx.notify();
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
        self.audio_loading = true;
        self.audio_error = None;
        self.audio_position_ms = 0;
        cx.notify();

        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let result = cx
                    .background_executor()
                    .spawn(async move { create_audio_playback(&path) })
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if view.audio_generation != generation {
                        return;
                    }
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
        if self.video_loading || self.video_frames.is_empty() {
            return;
        }
        self.video_playing = !self.video_playing;
        if self.video_playing {
            if self.video_position_ms >= self.video_duration_ms {
                self.video_position_ms = 0;
                self.video_frame_index = 0;
            }
            if let Some(audio) = &self.audio {
                audio.seek_ms(self.video_position_ms);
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
        let initial_position_ms = self.video_position_ms;
        let started_at = Instant::now();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_playing = view
                    .update(cx, |view, cx| {
                        if !view.visible
                            || view.video_generation != generation
                            || view.video_clock_generation != clock_generation
                            || !view.video_playing
                            || view.video_frames.is_empty()
                        {
                            return false;
                        }
                        let elapsed_ms = started_at.elapsed().as_millis() as u64;
                        let audio_position_ms = view
                            .audio
                            .as_ref()
                            .filter(|audio| audio.is_playing())
                            .map(AudioPlayback::position_ms);
                        view.video_position_ms = audio_position_ms
                            .unwrap_or_else(|| initial_position_ms.saturating_add(elapsed_ms));
                        view.video_position_ms = view.video_position_ms.min(view.video_duration_ms);
                        view.video_frame_index = view
                            .video_frames
                            .iter()
                            .rposition(|frame| frame.timestamp_ms <= view.video_position_ms)
                            .unwrap_or(0);
                        if view.video_position_ms >= view.video_duration_ms {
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
        self.video_frame_index = 0;
        if let Some(audio) = &self.audio {
            audio.set_playing(false);
            audio.seek_ms(0);
        }
        cx.notify();
    }

    fn seek_video_playback(&mut self, position_ms: u64, cx: &mut Context<Self>) {
        self.video_position_ms = position_ms.min(self.video_duration_ms);
        self.video_frame_index = self
            .video_frames
            .iter()
            .rposition(|frame| frame.timestamp_ms <= self.video_position_ms)
            .unwrap_or(0);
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
                        .bg(rgb(0x08080a))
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
                        .on_scroll_wheel(cx.listener(
                            |this, event: &gpui::ScrollWheelEvent, _, cx| {
                                let delta = event.delta.pixel_delta(px(1.)).y;
                                cx.stop_propagation();
                                this.zoom_by(if delta < px(0.) { 0.25 } else { -0.25 }, cx);
                            },
                        ))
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
                        .border_color(rgb(0x45454b))
                        .bg(rgba(0xF2242428)),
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
                            .text_color(rgb(0xffffff))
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
                        .bg(rgb(0x242428))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(0xffffff))
                        .child(fluent_icon("DismissRegular", "light", 20.))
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
                                .bg(rgb(0x242428))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(0xffffff))
                                .child(fluent_icon("ChevronLeftRegular", "light", 24.))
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
                                .bg(rgb(0x242428))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(0xffffff))
                                .child(fluent_icon("ChevronRightRegular", "light", 24.))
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
                format!("{} páginas", self.pdf_pages.len()).into()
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
            let video_frame = self
                .video_frames
                .get(
                    self.video_frame_index
                        .min(self.video_frames.len().saturating_sub(1)),
                )
                .cloned();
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
                format!(
                    "Vídeo pronto; o áudio não pôde ser reproduzido: {}",
                    self.video_audio_error.as_deref().unwrap_or_default()
                )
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
                        .bg(rgb(0x101014))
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
                            .child(format!("Áudio do vídeo indisponível: {error}")),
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
                                    element.on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_audio_playback(cx);
                                    }))
                                })
                                .when(local_video, |element| {
                                    element.on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_video_playback(cx);
                                    }))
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
                                    element.on_click(cx.listener(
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
                                    element.on_click(cx.listener(|this, _, _, cx| {
                                        if this.video_path.is_some() {
                                            this.stop_video_playback(cx);
                                        } else {
                                            this.stop_audio_playback(cx);
                                        }
                                    }))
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
            .border_color(rgb(if is_image { 0x08080a } else { theme.line }))
            .bg(rgb(if is_image { 0x08080a } else { theme.surface }))
            .when(!is_image, |element| element.child(header))
            .child(content);
        let overlay = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(if is_image {
                rgba(0xCC08080A)
            } else {
                rgba(0x00000099)
            })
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

struct DecodedVideo {
    frames: Vec<VideoFrame>,
    duration_ms: u64,
    audio: Option<AudioPlayback>,
    audio_error: Option<String>,
}

/// Decode local H.264 MP4 attachments on a blocking worker. The file demuxer
/// reads the container; the local media engine owns native H.264 decoding.
fn decode_mp4_video(source: &str) -> Result<DecodedVideo, String> {
    use std::io::BufReader;

    let path = resolve_media_path(source)?;
    let file = std::fs::File::open(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let file_size = file
        .metadata()
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?
        .len();
    let mut mp4 = mp4::Mp4Reader::read_header(BufReader::new(file), file_size)
        .map_err(|error| format!("Could not demux MP4 video: {error}"))?;
    let (video_track_id, video_timescale, video_duration_ticks, avc_config) = {
        let video_track = mp4
            .tracks()
            .values()
            .find(|track| track.media_type().ok() == Some(mp4::MediaType::H264))
            .ok_or_else(|| "Video preview currently supports H.264 MP4 attachments".to_owned())?;
        let avc_config = video_track
            .trak
            .mdia
            .minf
            .stbl
            .stsd
            .avc1
            .as_ref()
            .ok_or_else(|| "The MP4 video track has no AVC decoder configuration".to_owned())?
            .avcc
            .clone();
        (
            video_track.track_id(),
            video_track.timescale(),
            video_track.trak.mdia.mdhd.duration,
            avc_config,
        )
    };
    if video_timescale == 0 {
        return Err("The H.264 MP4 track has an invalid time scale".to_owned());
    }
    let video_duration_ms =
        (u128::from(video_duration_ticks) * 1_000 / u128::from(video_timescale)) as u64;
    let video_sample_count = mp4
        .sample_count(video_track_id)
        .map_err(|error| format!("Could not inspect MP4 samples: {error}"))?;
    let nal_length_size = usize::from(avc_config.length_size_minus_one & 0x03) + 1;
    let mut parameter_sets = avc_config
        .sequence_parameter_sets
        .iter()
        .map(|unit| unit.bytes.clone())
        .collect::<Vec<_>>();
    parameter_sets.extend(
        avc_config
            .picture_parameter_sets
            .iter()
            .map(|unit| unit.bytes.clone())
            .collect::<Vec<_>>(),
    );
    if !parameter_sets
        .iter()
        .any(|unit| unit.first().is_some_and(|header| header & 0x1f == 7))
        || !parameter_sets
            .iter()
            .any(|unit| unit.first().is_some_and(|header| header & 0x1f == 8))
    {
        return Err("The H.264 MP4 track is missing SPS/PPS configuration".to_owned());
    }

    let stream_config =
        superiorteams_media_engine::core::codec::EncodedVideoStreamConfig::from_h264_parameter_sets(
            nal_length_size as u8,
            parameter_sets,
        );
    let stream_config = stream_config
        .map(Arc::new)
        .map_err(|error| format!("Could not configure the native H.264 decoder: {error}"))?;
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut decoder = video_io
        .open_decoder(
            stream_config,
            superiorteams_media_engine::core::codec::HardwareAccelerationPolicy::PreferHardware,
            8,
        )
        .map_err(|error| format!("Could not initialize native H.264 decoder: {error}"))?;
    let mut frames = Vec::new();
    let mut last_packet_timestamp_ns: Option<u64> = None;
    let mut last_timestamp_ms = 0;
    for sample_id in 1..=video_sample_count {
        let Some(sample) = mp4
            .read_sample(video_track_id, sample_id)
            .map_err(|error| format!("Could not read MP4 video sample: {error}"))?
        else {
            continue;
        };
        let timestamp_ticks =
            (i128::from(sample.start_time) + i128::from(sample.rendering_offset)).max(0) as u128;
        let timestamp_ms = (timestamp_ticks * 1_000 / u128::from(video_timescale)) as u64;
        last_timestamp_ms = last_timestamp_ms.max(timestamp_ms);
        let raw_timestamp_ns = u64::try_from(
            timestamp_ticks.saturating_mul(1_000_000_000) / u128::from(video_timescale),
        )
        .unwrap_or(u64::MAX);
        let timestamp_ns = last_packet_timestamp_ns.map_or(raw_timestamp_ns, |previous| {
            raw_timestamp_ns.max(previous.saturating_add(1))
        });
        last_packet_timestamp_ns = Some(timestamp_ns);
        let duration_ns = (u128::from(sample.duration) * 1_000_000_000
            / u128::from(video_timescale))
        .max(1)
        .min(u128::from(u64::MAX)) as u64;
        let packet = superiorteams_media_engine::core::codec::EncodedVideoPacket::new(
            superiorteams_media_engine::core::codec::EncodedVideoPacketMetadata {
                sequence: u64::from(sample_id),
                timestamp_ns,
                duration_ns,
                keyframe: Some(sample.is_sync),
            },
            sample.bytes.to_vec(),
        )
        .map_err(|error| format!("Could not build native video packet: {error}"))?;
        decoder
            .decode(&packet)
            .map_err(|error| format!("Could not decode native H.264 frame: {error}"))?;
        append_native_video_frames(&video_io, decoder.as_ref(), &mut frames)?;
    }
    decoder
        .finish()
        .map_err(|error| format!("Could not finish native H.264 decoding: {error}"))?;
    append_native_video_frames(&video_io, decoder.as_ref(), &mut frames)?;
    if frames.is_empty() {
        return Err("The MP4 file contained no decodable H.264 frames".to_owned());
    }

    let audio_track_id = mp4
        .tracks()
        .values()
        .find(|track| track.media_type().ok() == Some(mp4::MediaType::AAC))
        .map(|track| track.track_id());
    let (audio, audio_error) = match audio_track_id {
        Some(track_id) => {
            match decode_mp4_aac(&mut mp4, track_id)
                .and_then(|decoded| create_audio_playback_from_decoded(decoded, false))
            {
                Ok(audio) => (Some(audio), None),
                Err(error) => (None, Some(error)),
            }
        }
        None => (None, None),
    };

    Ok(DecodedVideo {
        frames,
        duration_ms: video_duration_ms.max(last_timestamp_ms),
        audio,
        audio_error,
    })
}

fn append_native_video_frames(
    video_io: &superiorteams_media_engine::VideoIoService<
        superiorteams_media_engine::NativePlatformAdapters,
    >,
    decoder: &dyn superiorteams_media_engine::RealtimeVideoDecoder,
    output: &mut Vec<VideoFrame>,
) -> Result<(), String> {
    while let Some(frame) = decoder.try_next_frame() {
        let timestamp_ms = frame.metadata().timestamp_ns / 1_000_000;
        let preview = video_io
            .copy_for_preview(&frame)
            .map_err(|error| format!("Could not copy native video frame for preview: {error}"))?;
        let image = crate::ui::app::native_video_preview_to_render_image(preview)
            .ok_or_else(|| "Native video frame has an invalid preview layout".to_owned())?;
        output.push(VideoFrame {
            image,
            timestamp_ms,
        });
    }
    Ok(())
}

fn decode_mp4_aac(
    mp4: &mut mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    track_id: u32,
) -> Result<DecodedAudio, String> {
    use symphonia::core::{
        audio::{Channels, SampleBuffer},
        codecs::{CODEC_TYPE_AAC, CodecParameters, DecoderOptions},
        formats::Packet,
    };

    let (aac, sample_rate) = {
        let track = mp4
            .tracks()
            .get(&track_id)
            .ok_or_else(|| "The MP4 AAC track disappeared".to_owned())?;
        let aac = track
            .trak
            .mdia
            .minf
            .stbl
            .stsd
            .mp4a
            .as_ref()
            .and_then(|mp4a| mp4a.esds.as_ref())
            .map(|esds| esds.es_desc.dec_config.dec_specific.clone())
            .ok_or_else(|| "The MP4 AAC track has no decoder configuration".to_owned())?;
        let sample_rate = track
            .sample_freq_index()
            .map_err(|error| format!("Invalid AAC sample rate: {error}"))?
            .freq();
        (aac, sample_rate)
    };
    if aac.profile != 2 {
        return Err(format!(
            "AAC object type {} in video attachments is unsupported (AAC-LC required)",
            aac.profile
        ));
    }
    let channel_mask = match aac.chan_conf {
        1 => Channels::FRONT_LEFT,
        2 => Channels::FRONT_LEFT | Channels::FRONT_RIGHT,
        3 => Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE,
        4 => {
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::FRONT_CENTRE
                | Channels::REAR_CENTRE
        }
        5 => {
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::FRONT_CENTRE
                | Channels::REAR_LEFT
                | Channels::REAR_RIGHT
        }
        6 => {
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::FRONT_CENTRE
                | Channels::LFE1
                | Channels::REAR_LEFT
                | Channels::REAR_RIGHT
        }
        7 => {
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::FRONT_CENTRE
                | Channels::LFE1
                | Channels::REAR_LEFT
                | Channels::REAR_RIGHT
                | Channels::SIDE_LEFT
                | Channels::SIDE_RIGHT
        }
        _ => return Err("The MP4 AAC track has an unsupported channel layout".to_owned()),
    };
    let extra_data = Box::from([
        (aac.profile << 3) | (aac.freq_index >> 1),
        ((aac.freq_index & 1) << 7) | (aac.chan_conf << 3),
    ]);
    let mut codec_params = CodecParameters::new();
    codec_params
        .for_codec(CODEC_TYPE_AAC)
        .with_sample_rate(sample_rate)
        .with_channels(channel_mask)
        .with_extra_data(extra_data);
    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|error| format!("Could not initialize MP4 AAC decoder: {error}"))?;
    let sample_count = mp4
        .sample_count(track_id)
        .map_err(|error| format!("Could not inspect MP4 AAC samples: {error}"))?;
    let mut samples = Vec::new();
    let mut decoded_rate = sample_rate;
    let mut decoded_channels = u16::from(aac.chan_conf);
    for sample_id in 1..=sample_count {
        let Some(sample) = mp4
            .read_sample(track_id, sample_id)
            .map_err(|error| format!("Could not read MP4 AAC sample: {error}"))?
        else {
            continue;
        };
        let packet = Packet::new_from_slice(
            track_id,
            sample.start_time,
            u64::from(sample.duration),
            sample.bytes.as_ref(),
        );
        let decoded = decoder
            .decode(&packet)
            .map_err(|error| format!("Could not decode MP4 AAC sample: {error}"))?;
        let spec = *decoded.spec();
        decoded_rate = spec.rate;
        decoded_channels = spec.channels.count() as u16;
        let mut packet_samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        packet_samples.copy_interleaved_ref(decoded);
        samples.extend_from_slice(packet_samples.samples());
    }
    if samples.is_empty() {
        return Err("MP4 AAC track contained no decodable samples".to_owned());
    }
    Ok(DecodedAudio {
        samples,
        sample_rate: decoded_rate,
        channels: decoded_channels,
    })
}

fn create_audio_playback(source: &str) -> Result<AudioPlayback, String> {
    let decoded = decode_audio_file(source)?;
    create_audio_playback_from_decoded(decoded, true)
}

fn create_audio_playback_from_decoded(
    decoded: DecodedAudio,
    start_playing: bool,
) -> Result<AudioPlayback, String> {
    let position_frames = Arc::new(AtomicU64::new(0));
    let playing = Arc::new(AtomicBool::new(start_playing));
    let finished = Arc::new(AtomicBool::new(false));
    let (commands, command_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let worker_position = position_frames.clone();
    let worker_playing = playing.clone();
    let worker_finished = finished.clone();
    let worker = thread::Builder::new()
        .name("superior-attachment-audio".into())
        .spawn(move || {
            run_attachment_audio_worker(
                decoded,
                start_playing,
                command_rx,
                ready_tx,
                worker_position,
                worker_playing,
                worker_finished,
            );
        })
        .map_err(|error| format!("Could not start native audio worker: {error}"))?;
    let (sample_rate, duration_ms) = match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(info)) => info,
        Ok(Err(error)) => {
            let _ = commands.send(AudioPlaybackCommand::Stop);
            let _ = worker.join();
            return Err(error);
        }
        Err(error) => {
            let _ = commands.send(AudioPlaybackCommand::Stop);
            let _ = worker.join();
            return Err(format!("Native audio output did not start: {error}"));
        }
    };
    Ok(AudioPlayback {
        position_frames,
        playing,
        finished,
        commands,
        worker: Some(worker),
        duration_ms,
        sample_rate,
    })
}

enum NativeAudioSubmitError {
    Backpressure,
    Failed(String),
}

trait AttachmentAudioOutputSession {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn maximum_frames_per_buffer(&self) -> usize;
    fn frames_played(&self) -> u64;
    fn try_submit(&self, samples: &[f32]) -> Result<(), NativeAudioSubmitError>;
    fn stop(&mut self);
}

impl<S> AttachmentAudioOutputSession for ManagedMediaSession<S>
where
    S: ManagedMediaSessionPort + BufferedAudioPlaybackSessionPort + 'static,
    for<'a> S::Buffer<'a>: AudioPlaybackBufferPort,
{
    fn sample_rate(&self) -> u32 {
        self.native().playback_format().sample_rate_hz()
    }

    fn channels(&self) -> u16 {
        self.native().playback_format().channels()
    }

    fn maximum_frames_per_buffer(&self) -> usize {
        self.native().maximum_frames_per_buffer()
    }

    fn frames_played(&self) -> u64 {
        self.native().playback_frames_played()
    }

    fn try_submit(&self, samples: &[f32]) -> Result<(), NativeAudioSubmitError> {
        let channels = usize::from(self.channels());
        if channels == 0 || samples.is_empty() || !samples.len().is_multiple_of(channels) {
            return Err(NativeAudioSubmitError::Failed(
                "Native audio block has an invalid interleaved layout".into(),
            ));
        }
        let mut buffer = self.native().try_acquire_buffer().map_err(|error| {
            if S::is_acquire_backpressure(&error) {
                NativeAudioSubmitError::Backpressure
            } else {
                NativeAudioSubmitError::Failed(error.to_string())
            }
        })?;
        let maximum_samples = buffer
            .maximum_frames_per_channel()
            .checked_mul(channels)
            .ok_or_else(|| {
                NativeAudioSubmitError::Failed("Native audio buffer size overflowed".into())
            })?;
        if samples.len() > maximum_samples {
            return Err(NativeAudioSubmitError::Failed(
                "Native audio block exceeds the engine buffer capacity".into(),
            ));
        }
        buffer.samples_mut()[..samples.len()].copy_from_slice(samples);
        buffer.submit(samples.len() / channels).map_err(|error| {
            if <S::Buffer<'_> as AudioPlaybackBufferPort>::is_submit_backpressure(&error) {
                NativeAudioSubmitError::Backpressure
            } else {
                NativeAudioSubmitError::Failed(error.to_string())
            }
        })
    }

    fn stop(&mut self) {
        let _ = ManagedMediaSession::stop(self);
    }
}

fn open_attachment_audio_output() -> Result<Box<dyn AttachmentAudioOutputSession>, String> {
    #[cfg(target_os = "macos")]
    {
        let request = superiorteams_media_engine::MacAudioPlaybackConfig::new(2, 1_024)
            .map_err(|error| error.to_string())?;
        let session = NativeMediaEngine::for_host()
            .audio()
            .start_playback("attachment-preview", request)
            .map_err(|error| error.to_string())?;
        return Ok(Box::new(session));
    }

    #[cfg(target_os = "linux")]
    {
        let session = NativeMediaEngine::for_host()
            .audio()
            .start_playback("attachment-preview", None)
            .map_err(|error| error.to_string())?;
        return Ok(Box::new(session));
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    Err("Native media engine audio output is unavailable on this platform".into())
}

fn run_attachment_audio_worker(
    decoded: DecodedAudio,
    start_playing: bool,
    commands: mpsc::Receiver<AudioPlaybackCommand>,
    ready: mpsc::SyncSender<Result<(u32, u64), String>>,
    position_frames: Arc<AtomicU64>,
    playing_state: Arc<AtomicBool>,
    finished_state: Arc<AtomicBool>,
) {
    let (mut output, mut samples) = match open_and_convert_attachment_audio(&decoded) {
        Ok(output) => output,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut sample_rate = output.sample_rate();
    let mut channels = usize::from(output.channels());
    let mut total_frames = u64::try_from(samples.len() / channels.max(1)).unwrap_or(u64::MAX);
    let duration_ms = (u128::from(total_frames) * 1_000 / u128::from(sample_rate.max(1))) as u64;
    if ready.send(Ok((sample_rate, duration_ms))).is_err() {
        output.stop();
        return;
    }

    let mut cursor = 0_u64;
    let mut session_base_frame = 0_u64;
    let mut playing = start_playing;
    playing_state.store(playing, Ordering::Release);
    loop {
        let mut stop_requested = false;
        while let Ok(command) = commands.try_recv() {
            match command {
                AudioPlaybackCommand::SetPlaying(value) => {
                    playing = value;
                    playing_state.store(value, Ordering::Release);
                }
                AudioPlaybackCommand::Seek(position_ms) => {
                    output.stop();
                    let reopened = open_and_convert_attachment_audio(&decoded);
                    match reopened {
                        Ok((replacement, replacement_samples)) => {
                            output = replacement;
                            samples = replacement_samples;
                            sample_rate = output.sample_rate();
                            channels = usize::from(output.channels());
                            total_frames =
                                u64::try_from(samples.len() / channels.max(1)).unwrap_or(u64::MAX);
                            let target = (u128::from(position_ms) * u128::from(sample_rate.max(1))
                                / 1_000)
                                .min(u128::from(total_frames))
                                as u64;
                            session_base_frame = target;
                            cursor = target;
                            position_frames.store(target, Ordering::Release);
                            finished_state.store(target >= total_frames, Ordering::Release);
                            if target >= total_frames {
                                playing = false;
                                playing_state.store(false, Ordering::Release);
                            }
                        }
                        Err(_) => {
                            playing = false;
                            playing_state.store(false, Ordering::Release);
                            finished_state.store(true, Ordering::Release);
                            stop_requested = true;
                            break;
                        }
                    }
                }
                AudioPlaybackCommand::Stop => {
                    stop_requested = true;
                    break;
                }
            }
        }
        if stop_requested {
            break;
        }

        let played = session_base_frame
            .saturating_add(output.frames_played())
            .min(total_frames);
        position_frames.store(played, Ordering::Release);
        if playing {
            if cursor >= total_frames && played >= cursor {
                finished_state.store(true, Ordering::Release);
                playing_state.store(false, Ordering::Release);
                playing = false;
            } else if cursor < total_frames && cursor <= played {
                let maximum_frames = output.maximum_frames_per_buffer().min(960).max(1);
                let frame_count = (total_frames - cursor).min(maximum_frames as u64) as usize;
                let sample_start = cursor as usize * channels;
                let sample_end = sample_start + frame_count * channels;
                match output.try_submit(&samples[sample_start..sample_end]) {
                    Ok(()) => cursor += frame_count as u64,
                    Err(NativeAudioSubmitError::Backpressure) => {}
                    Err(NativeAudioSubmitError::Failed(detail)) => {
                        let _ = detail;
                        finished_state.store(true, Ordering::Release);
                        playing_state.store(false, Ordering::Release);
                        playing = false;
                    }
                }
            }
        }
        thread::sleep(if playing {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(10)
        });
    }
    output.stop();
}

fn open_and_convert_attachment_audio(
    decoded: &DecodedAudio,
) -> Result<(Box<dyn AttachmentAudioOutputSession>, Vec<f32>), String> {
    let output = open_attachment_audio_output()?;
    let samples = convert_audio_format(
        &decoded.samples,
        decoded.sample_rate,
        decoded.channels,
        output.sample_rate(),
        output.channels(),
    )?;
    Ok((output, samples))
}

fn convert_audio_format(
    source: &[f32],
    source_rate: u32,
    source_channels: u16,
    target_rate: u32,
    target_channels: u16,
) -> Result<Vec<f32>, String> {
    if source_rate == 0 || target_rate == 0 || source_channels == 0 || target_channels == 0 {
        return Err("Audio stream has an invalid sample rate or channel count".into());
    }
    let source_channels = usize::from(source_channels);
    let target_channels = usize::from(target_channels);
    let source_frames = source.len() / source_channels;
    if source_frames == 0 {
        return Err("Audio stream contains no samples".into());
    }
    let target_frames = usize::try_from(
        (source_frames as u128 * u128::from(target_rate)).div_ceil(u128::from(source_rate)),
    )
    .map_err(|_| "Decoded audio is too large".to_owned())?;
    let capacity = target_frames
        .checked_mul(target_channels)
        .ok_or_else(|| "Decoded audio is too large".to_owned())?;
    let mut target = Vec::with_capacity(capacity);
    for frame in 0..target_frames {
        let source_position = frame as f64 * f64::from(source_rate) / f64::from(target_rate);
        let first = (source_position.floor() as usize).min(source_frames - 1);
        let second = (first + 1).min(source_frames - 1);
        let weight = (source_position - first as f64) as f32;
        for channel in 0..target_channels {
            let sample = if target_channels == 1 && source_channels > 1 {
                let mut mixed = 0.0;
                for source_channel in 0..source_channels {
                    let a = source[first * source_channels + source_channel];
                    let b = source[second * source_channels + source_channel];
                    mixed += a + (b - a) * weight;
                }
                mixed / source_channels as f32
            } else {
                let source_channel = if source_channels == 1 {
                    0
                } else {
                    channel.min(source_channels - 1)
                };
                let a = source[first * source_channels + source_channel];
                let b = source[second * source_channels + source_channel];
                a + (b - a) * weight
            };
            target.push(sample);
        }
    }
    Ok(target)
}

struct DecodedAudio {
    samples: Vec<f32>,
    sample_rate: u32,
    channels: u16,
}

fn decode_audio_file(source: &str) -> Result<DecodedAudio, String> {
    use symphonia::core::{
        audio::SampleBuffer, codecs::DecoderOptions, errors::Error as SymphoniaError,
        formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
    };

    let path = resolve_media_path(source)?;
    let file = std::fs::File::open(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|error| format!("Could not inspect audio file: {error}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "Audio file has no default track".to_owned())?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|error| format!("Unsupported audio codec: {error}"))?;
    let mut samples = Vec::new();
    let mut sample_rate = codec_params.sample_rate.unwrap_or_default();
    let mut channels = codec_params
        .channels
        .map(|channels| channels.count() as u16);

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                return Err("Chained audio streams are not supported".to_owned());
            }
            Err(error) => return Err(format!("Could not read audio packet: {error}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(error) => return Err(format!("Could not decode audio packet: {error}")),
        };
        let spec = *decoded.spec();
        if sample_rate == 0 {
            sample_rate = spec.rate;
        }
        if channels.is_none() {
            channels = Some(spec.channels.count() as u16);
        }
        if sample_rate != spec.rate || channels != Some(spec.channels.count() as u16) {
            return Err("Audio format changes within the selected track".to_owned());
        }
        let mut packet_samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        packet_samples.copy_interleaved_ref(decoded);
        samples.extend_from_slice(packet_samples.samples());
    }

    let channels = channels.unwrap_or_default();
    if sample_rate == 0 || channels == 0 || samples.is_empty() {
        return Err("Audio file contains no decodable samples".to_owned());
    }
    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
    })
}

fn resolve_media_path(source: &str) -> Result<PathBuf, String> {
    if let Ok(url) = url::Url::parse(source) {
        if url.scheme() == "file" {
            return url
                .to_file_path()
                .map_err(|_| "Invalid local media file URL".to_owned());
        }
        if url.scheme() == "qrc" {
            let path = url.path();
            let source = path
                .find("assets/")
                .map(|index| &path[index..])
                .ok_or_else(|| "The Qt resource path does not map to a local asset".to_owned())?;
            return Ok(PathBuf::from(super::resolve_chat_asset_path(source)));
        }
        if !url.scheme().is_empty() {
            return Err("Media playback requires a locally cached file".to_owned());
        }
    }
    let path = PathBuf::from(super::resolve_chat_asset_path(source));
    Ok(path)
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
