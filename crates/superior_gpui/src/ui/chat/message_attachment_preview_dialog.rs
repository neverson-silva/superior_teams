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
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use superiorteams_media_engine::{
    AacAudioDecoderConfig, AudioFormat, AudioPlaybackBufferPort, BufferedAudioPlaybackSessionPort,
    ManagedMediaSession, ManagedMediaSessionPort, NativeMediaEngine, StreamingAudioConverter,
    StreamingAudioDecoder, StreamingPacketAudioDecoder,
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
    seek_epoch: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    commands: mpsc::Sender<AudioPlaybackCommand>,
    worker: Option<thread::JoinHandle<()>>,
    duration_ms: u64,
    sample_rate: u32,
}

enum AudioPlaybackCommand {
    SetPlaying(bool),
    Seek(u64, u64),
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
        let clamped_ms = if self.duration_ms > 0 {
            position_ms.min(self.duration_ms)
        } else {
            position_ms
        };
        let frames = (u128::from(clamped_ms) * u128::from(self.sample_rate) / 1_000) as u64;
        let epoch = self.seek_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.position_frames.store(frames, Ordering::Release);
        self.finished.store(
            self.duration_ms > 0 && clamped_ms >= self.duration_ms,
            Ordering::Release,
        );
        let _ = self
            .commands
            .send(AudioPlaybackCommand::Seek(clamped_ms, epoch));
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
                        .spawn(async move { create_video_playback(&decode_path, cancel_flag) })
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
                    .spawn(async move { create_audio_playback(&path, cancel_flag) })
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
                            next_frame = player.advance_to(view.video_position_ms);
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
        let shared = player.shared();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let frame = cx
                    .background_executor()
                    .spawn(async move { wait_for_seek_frame(&shared, epoch) })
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

const MAX_VIDEO_PREFETCH_FRAMES: usize = 3;
const MAX_VIDEO_PREFETCH_BYTES: usize = 48 * 1024 * 1024;
const VIDEO_DECODER_QUEUE_CAPACITY: usize = 2;
const AUDIO_STREAM_INPUT_FRAMES: usize = 2_048;
const AUDIO_OUTPUT_CHUNK_FRAMES: usize = 960;

fn video_prefetch_capacity(frame_bytes: usize) -> usize {
    (MAX_VIDEO_PREFETCH_BYTES / frame_bytes.max(1)).clamp(1, MAX_VIDEO_PREFETCH_FRAMES)
}

struct VideoStartup {
    player: VideoPlayback,
    initial_frame: VideoFrame,
    duration_ms: u64,
    audio: Option<AudioPlayback>,
    audio_error: Option<String>,
}

struct VideoPrefetchState {
    frames: VecDeque<VideoFrame>,
    prefetch_capacity: usize,
    pending_seek_ms: Option<u64>,
    epoch: u64,
    seek_in_progress: bool,
    just_seeked: bool,
    eof: bool,
    stopped: bool,
    error: Option<String>,
}

struct VideoShared {
    state: Mutex<VideoPrefetchState>,
    wake: Condvar,
}

impl VideoShared {
    fn is_interrupted(&self, local_epoch: u64) -> bool {
        let state = self.state.lock().expect("video prefetch mutex poisoned");
        state.stopped || state.epoch != local_epoch || state.pending_seek_ms.is_some()
    }
}

struct VideoPlayback {
    shared: Arc<VideoShared>,
    worker: Option<thread::JoinHandle<()>>,
}

impl VideoPlayback {
    fn shared(&self) -> Arc<VideoShared> {
        Arc::clone(&self.shared)
    }

    fn seek_ms(&self, position_ms: u64) -> u64 {
        let mut state = self
            .shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned");
        state.epoch = state.epoch.wrapping_add(1);
        state.pending_seek_ms = Some(position_ms);
        state.frames.clear();
        state.seek_in_progress = true;
        state.just_seeked = false;
        state.eof = false;
        state.error = None;
        let epoch = state.epoch;
        self.shared.wake.notify_all();
        epoch
    }

    fn advance_to(&self, position_ms: u64) -> Option<VideoFrame> {
        let mut state = self
            .shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned");
        if state.seek_in_progress {
            return None;
        }
        if state.just_seeked {
            if let Some(frame) = state.frames.pop_front() {
                state.just_seeked = false;
                self.shared.wake.notify_all();
                return Some(frame);
            }
            state.just_seeked = false;
        }
        let mut selected = None;
        while state
            .frames
            .front()
            .is_some_and(|frame| frame.timestamp_ms <= position_ms)
        {
            selected = state.frames.pop_front();
        }
        if selected.is_some() {
            self.shared.wake.notify_all();
        }
        selected
    }

    fn is_eof(&self) -> bool {
        self.shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned")
            .eof
    }

    fn has_queued_frames(&self) -> bool {
        !self
            .shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned")
            .frames
            .is_empty()
    }

    fn take_error(&self) -> Option<String> {
        self.shared
            .state
            .lock()
            .expect("video prefetch mutex poisoned")
            .error
            .take()
    }

    fn stop(&mut self) {
        {
            let mut state = self
                .shared
                .state
                .lock()
                .expect("video prefetch mutex poisoned");
            state.stopped = true;
            state.frames.clear();
            self.shared.wake.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for VideoPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait_for_seek_frame(shared: &VideoShared, target_epoch: u64) -> Option<VideoFrame> {
    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
    while !state.stopped
        && state.epoch == target_epoch
        && state.seek_in_progress
        && state.error.is_none()
    {
        state = shared
            .wake
            .wait(state)
            .expect("video prefetch mutex poisoned");
    }
    if state.stopped || state.epoch != target_epoch {
        return None;
    }
    if state.just_seeked {
        if let Some(frame) = state.frames.pop_front() {
            state.just_seeked = false;
            shared.wake.notify_all();
            return Some(frame);
        }
        state.just_seeked = false;
    }
    None
}

struct Mp4VideoMetadata {
    video_track_id: u32,
    video_timescale: u32,
    video_sample_count: u32,
    duration_ms: u64,
    stream_config: Arc<superiorteams_media_engine::core::codec::EncodedVideoStreamConfig>,
    audio_track_id: Option<u32>,
}

fn open_mp4_reader(
    path: &PathBuf,
) -> Result<mp4::Mp4Reader<std::io::BufReader<std::fs::File>>, String> {
    use std::io::BufReader;

    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let file_size = file
        .metadata()
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?
        .len();
    mp4::Mp4Reader::read_header(BufReader::new(file), file_size)
        .map_err(|error| format!("Could not demux MP4 video: {error}"))
}

fn inspect_mp4_video(
    path: &PathBuf,
) -> Result<
    (
        mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
        Mp4VideoMetadata,
    ),
    String,
> {
    let mp4 = open_mp4_reader(path)?;
    let (video_track_id, video_timescale, video_duration_ticks, stts_ticks, avc_config) = {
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
            mp4_track_stts_duration_ticks(video_track),
            avc_config,
        )
    };
    if video_timescale == 0 {
        return Err("The H.264 MP4 track has an invalid time scale".to_owned());
    }
    let duration_ms = (u128::from(video_duration_ticks.max(stts_ticks)) * 1_000
        / u128::from(video_timescale)) as u64;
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
        )
        .map(Arc::new)
        .map_err(|error| format!("Could not configure the native H.264 decoder: {error}"))?;

    let audio_track_id = mp4
        .tracks()
        .values()
        .find(|track| track.media_type().ok() == Some(mp4::MediaType::AAC))
        .map(|track| track.track_id());

    let metadata = Mp4VideoMetadata {
        video_track_id,
        video_timescale,
        video_sample_count,
        duration_ms,
        stream_config,
        audio_track_id,
    };
    Ok((mp4, metadata))
}

fn mp4_track_stts_duration_ticks(track: &mp4::Mp4Track) -> u64 {
    if !track.trafs.is_empty() {
        return u64::from(track.sample_count()) * u64::from(track.default_sample_duration);
    }
    track
        .trak
        .mdia
        .minf
        .stbl
        .stts
        .entries
        .iter()
        .fold(0_u64, |acc, entry| {
            acc.saturating_add(u64::from(entry.sample_count) * u64::from(entry.sample_delta))
        })
}

fn mp4_sample_id_for_ticks(track: &mp4::Mp4Track, target_ticks: u64) -> u32 {
    let sample_count = track.sample_count();
    if sample_count == 0 {
        return 1;
    }
    if !track.trafs.is_empty() {
        if track.default_sample_duration == 0 {
            return 1;
        }
        return ((target_ticks / u64::from(track.default_sample_duration)) + 1)
            .clamp(1, u64::from(sample_count)) as u32;
    }
    let mut sample_id = 1_u32;
    let mut elapsed = 0_u64;
    for entry in &track.trak.mdia.minf.stbl.stts.entries {
        let span = u64::from(entry.sample_count).saturating_mul(u64::from(entry.sample_delta));
        if target_ticks < elapsed.saturating_add(span) {
            let offset = if entry.sample_delta == 0 {
                0
            } else {
                (target_ticks - elapsed) / u64::from(entry.sample_delta)
            };
            return sample_id
                .saturating_add(u32::try_from(offset).unwrap_or(u32::MAX))
                .min(sample_count);
        }
        sample_id = sample_id.saturating_add(entry.sample_count);
        elapsed = elapsed.saturating_add(span);
    }
    sample_count
}

fn mp4_sync_sample_at_or_before(track: &mp4::Mp4Track, target_sample_id: u32) -> u32 {
    if !track.trafs.is_empty() {
        let trafs = track.trafs.len() as u32;
        let per_traf = (track.sample_count() / trafs.max(1)).max(1);
        let candidate = (target_sample_id / per_traf) * per_traf;
        return candidate.max(1).min(track.sample_count().max(1));
    }
    if let Some(stss) = &track.trak.mdia.minf.stbl.stss
        && !stss.entries.is_empty()
    {
        let idx = stss.entries.partition_point(|&id| id <= target_sample_id);
        return if idx == 0 {
            stss.entries[0]
        } else {
            stss.entries[idx - 1]
        };
    }
    target_sample_id.max(1)
}

fn convert_decoded_video_frame(
    video_io: &superiorteams_media_engine::VideoIoService<
        superiorteams_media_engine::NativePlatformAdapters,
    >,
    frame: &superiorteams_media_engine::core::frame::VideoFrame,
) -> Result<(VideoFrame, usize), String> {
    let timestamp_ms = frame.metadata().timestamp_ns / 1_000_000;
    let preview = video_io
        .copy_for_preview(frame)
        .map_err(|error| format!("Could not copy native video frame for preview: {error}"))?;
    let frame_bytes = (preview.width as usize)
        .saturating_mul(preview.height as usize)
        .saturating_mul(4)
        .max(1);
    let image = crate::ui::app::native_video_preview_to_render_image(preview)
        .ok_or_else(|| "Native video frame has an invalid preview layout".to_owned())?;
    Ok((
        VideoFrame {
            image,
            timestamp_ms,
        },
        frame_bytes,
    ))
}

fn decode_single_mp4_sample(
    sample_id: u32,
    sample: &mp4::Mp4Sample,
    video_timescale: u32,
    last_packet_timestamp_ns: &mut Option<u64>,
    decoder: &mut dyn superiorteams_media_engine::RealtimeVideoDecoder,
) -> Result<(), String> {
    let timestamp_ticks =
        (i128::from(sample.start_time) + i128::from(sample.rendering_offset)).max(0) as u128;
    let raw_timestamp_ns =
        u64::try_from(timestamp_ticks.saturating_mul(1_000_000_000) / u128::from(video_timescale))
            .unwrap_or(u64::MAX);
    let timestamp_ns = last_packet_timestamp_ns.map_or(raw_timestamp_ns, |previous| {
        raw_timestamp_ns.max(previous.saturating_add(1))
    });
    *last_packet_timestamp_ns = Some(timestamp_ns);
    let duration_ns = (u128::from(sample.duration) * 1_000_000_000 / u128::from(video_timescale))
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
        .map_err(|error| format!("Could not decode native H.264 frame: {error}"))
}

/// Open a local H.264 MP4 attachment for progressive playback. Decodes only
/// until the first preview frame is ready on the video worker, then continues
/// prefetching inside a bounded window with backpressure.
fn create_video_playback(source: &str, cancelled: Arc<AtomicBool>) -> Result<VideoStartup, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Video preview cancelled".to_owned());
    }
    let path = resolve_media_path(source)?;
    let (mp4, metadata) = inspect_mp4_video(&path)?;
    if cancelled.load(Ordering::Acquire) {
        return Err("Video preview cancelled".to_owned());
    }

    let (audio, audio_error) = match metadata.audio_track_id {
        Some(track_id) => {
            let audio_path = path.clone();
            let audio_cancel = cancelled.clone();
            match start_audio_playback_worker(
                move || Mp4AacAudioSource::open(&audio_path, track_id).map(|s| Box::new(s) as _),
                false,
                audio_cancel,
            ) {
                Ok(audio) => (Some(audio), None),
                Err(error) => (None, Some(error)),
            }
        }
        None => (None, None),
    };

    if cancelled.load(Ordering::Acquire) {
        return Err("Video preview cancelled".to_owned());
    }

    let duration_ms = metadata.duration_ms;
    let shared = Arc::new(VideoShared {
        state: Mutex::new(VideoPrefetchState {
            frames: VecDeque::new(),
            prefetch_capacity: MAX_VIDEO_PREFETCH_FRAMES,
            pending_seek_ms: None,
            epoch: 0,
            seek_in_progress: false,
            just_seeked: false,
            eof: false,
            stopped: false,
            error: None,
        }),
        wake: Condvar::new(),
    });
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<VideoFrame, String>>(1);
    let worker_shared = Arc::clone(&shared);
    let worker_cancelled = Arc::clone(&cancelled);
    let worker = thread::Builder::new()
        .name("superior-attachment-video".into())
        .spawn(move || {
            run_attachment_video_worker_startup(
                mp4,
                metadata,
                worker_shared,
                worker_cancelled,
                ready_tx,
            );
        })
        .map_err(|error| format!("Could not start native video worker: {error}"))?;

    let deadline = Instant::now() + Duration::from_secs(10);
    let initial_frame = loop {
        if cancelled.load(Ordering::Acquire) {
            let mut player = VideoPlayback {
                shared,
                worker: Some(worker),
            };
            player.stop();
            return Err("Video preview cancelled".to_owned());
        }
        match ready_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(frame)) => break frame,
            Ok(Err(error)) => {
                let mut player = VideoPlayback {
                    shared,
                    worker: Some(worker),
                };
                player.stop();
                return Err(error);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() >= deadline {
                    let mut player = VideoPlayback {
                        shared,
                        worker: Some(worker),
                    };
                    player.stop();
                    return Err("Native video decoder did not produce an initial frame".to_owned());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut player = VideoPlayback {
                    shared,
                    worker: Some(worker),
                };
                player.stop();
                return Err("Native video worker exited before producing a frame".to_owned());
            }
        }
    };

    Ok(VideoStartup {
        player: VideoPlayback {
            shared,
            worker: Some(worker),
        },
        duration_ms: duration_ms.max(initial_frame.timestamp_ms),
        initial_frame,
        audio,
        audio_error,
    })
}

fn run_attachment_video_worker_startup(
    mut mp4: mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    metadata: Mp4VideoMetadata,
    shared: Arc<VideoShared>,
    cancelled: Arc<AtomicBool>,
    ready_tx: mpsc::SyncSender<Result<VideoFrame, String>>,
) {
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut decoder = match video_io.open_decoder(
        metadata.stream_config.clone(),
        superiorteams_media_engine::core::codec::HardwareAccelerationPolicy::PreferHardware,
        VIDEO_DECODER_QUEUE_CAPACITY,
    ) {
        Ok(decoder) => decoder,
        Err(error) => {
            let _ = ready_tx.send(Err(format!(
                "Could not initialize native H.264 decoder: {error}"
            )));
            return;
        }
    };

    let mut last_packet_timestamp_ns: Option<u64> = None;
    let mut next_sample_id = 1_u32;
    let mut initial_frame: Option<(VideoFrame, usize)> = None;
    let mut prefetch_capacity: Option<usize> = None;
    let mut overflow_frames: Vec<VideoFrame> = Vec::new();

    while next_sample_id <= metadata.video_sample_count {
        if cancelled.load(Ordering::Acquire) || shared.is_interrupted(0) {
            let _ = decoder.finish();
            let _ = ready_tx.send(Err("Video preview cancelled".to_owned()));
            return;
        }
        let sample_id = next_sample_id;
        next_sample_id += 1;
        let sample = match mp4.read_sample(metadata.video_track_id, sample_id) {
            Ok(Some(sample)) => sample,
            Ok(None) => continue,
            Err(error) => {
                let _ = decoder.finish();
                let _ = ready_tx.send(Err(format!("Could not read MP4 video sample: {error}")));
                return;
            }
        };
        if let Err(error) = decode_single_mp4_sample(
            sample_id,
            &sample,
            metadata.video_timescale,
            &mut last_packet_timestamp_ns,
            decoder.as_mut(),
        ) {
            let _ = decoder.finish();
            let _ = ready_tx.send(Err(error));
            return;
        }
        while let Some(native_frame) = decoder.try_next_frame() {
            if let Some(capacity) = prefetch_capacity
                && overflow_frames.len() >= capacity
            {
                continue;
            }
            match convert_decoded_video_frame(&video_io, &native_frame) {
                Ok((converted, bytes)) => {
                    if initial_frame.is_none() {
                        prefetch_capacity = Some(video_prefetch_capacity(bytes));
                        initial_frame = Some((converted, bytes));
                    } else {
                        overflow_frames.push(converted);
                    }
                }
                Err(error) => {
                    let _ = decoder.finish();
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            }
        }
        if initial_frame.is_some() {
            break;
        }
    }

    if initial_frame.is_none() {
        if let Err(error) = decoder.finish() {
            let _ = ready_tx.send(Err(format!(
                "Could not finish native H.264 decoding: {error}"
            )));
            return;
        }
        while let Some(native_frame) = decoder.try_next_frame() {
            if let Some(capacity) = prefetch_capacity
                && overflow_frames.len() >= capacity
            {
                continue;
            }
            match convert_decoded_video_frame(&video_io, &native_frame) {
                Ok((converted, bytes)) => {
                    if initial_frame.is_none() {
                        prefetch_capacity = Some(video_prefetch_capacity(bytes));
                        initial_frame = Some((converted, bytes));
                    } else {
                        overflow_frames.push(converted);
                    }
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            }
        }
    }

    let Some((initial_frame, frame_bytes)) = initial_frame else {
        let _ = ready_tx.send(Err(
            "The MP4 file contained no decodable H.264 frames".to_owned()
        ));
        return;
    };

    let prefetch_capacity =
        prefetch_capacity.unwrap_or_else(|| video_prefetch_capacity(frame_bytes));
    {
        let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
        if state.stopped || cancelled.load(Ordering::Acquire) {
            let _ = decoder.finish();
            let _ = ready_tx.send(Err("Video preview cancelled".to_owned()));
            return;
        }
        state.prefetch_capacity = prefetch_capacity;
        for frame in overflow_frames.into_iter().take(prefetch_capacity) {
            state.frames.push_back(frame);
        }
        state.eof = next_sample_id > metadata.video_sample_count;
    }

    if ready_tx.send(Ok(initial_frame)).is_err() {
        let _ = decoder.finish();
        return;
    }

    run_attachment_video_worker(
        mp4,
        metadata,
        decoder,
        next_sample_id,
        last_packet_timestamp_ns,
        shared,
    );
}

fn push_video_frame_with_backpressure(
    shared: &VideoShared,
    local_epoch: u64,
    frame: VideoFrame,
    mark_seek_complete: bool,
) -> bool {
    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
    loop {
        if state.stopped || state.epoch != local_epoch || state.pending_seek_ms.is_some() {
            return false;
        }
        if state.frames.len() < state.prefetch_capacity {
            state.frames.push_back(frame);
            if mark_seek_complete {
                state.seek_in_progress = false;
                state.just_seeked = true;
            }
            shared.wake.notify_all();
            return true;
        }
        state = shared
            .wake
            .wait(state)
            .expect("video prefetch mutex poisoned");
    }
}

fn run_attachment_video_worker(
    mut mp4: mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    metadata: Mp4VideoMetadata,
    mut decoder: Box<dyn superiorteams_media_engine::RealtimeVideoDecoder>,
    mut next_sample_id: u32,
    mut last_packet_timestamp_ns: Option<u64>,
    shared: Arc<VideoShared>,
) {
    let video_io = NativeMediaEngine::for_host().realtime_video_io();
    let mut local_epoch = 0_u64;
    let mut seeking_target_ms: Option<u64> = None;
    let mut last_preroll: Option<VideoFrame> = None;

    loop {
        let seek_request = {
            let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
            loop {
                if state.stopped {
                    let _ = decoder.finish();
                    return;
                }
                if let Some(target_ms) = state.pending_seek_ms.take() {
                    local_epoch = state.epoch;
                    break Some(target_ms);
                }
                if !state.eof && state.frames.len() < state.prefetch_capacity {
                    break None;
                }
                state = shared
                    .wake
                    .wait(state)
                    .expect("video prefetch mutex poisoned");
            }
        };

        if let Some(target_ms) = seek_request {
            let _ = decoder.finish();
            last_preroll = None;
            seeking_target_ms = Some(target_ms);
            last_packet_timestamp_ns = None;
            decoder = match video_io.open_decoder(
                metadata.stream_config.clone(),
                superiorteams_media_engine::core::codec::HardwareAccelerationPolicy::PreferHardware,
                VIDEO_DECODER_QUEUE_CAPACITY,
            ) {
                Ok(new_decoder) => new_decoder,
                Err(error) => {
                    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                    if state.epoch == local_epoch && !state.stopped {
                        state.seek_in_progress = false;
                        state.error =
                            Some(format!("Could not reopen native H.264 decoder: {error}"));
                        shared.wake.notify_all();
                    }
                    continue;
                }
            };
            let target_ticks =
                (u128::from(target_ms) * u128::from(metadata.video_timescale) / 1_000) as u64;
            next_sample_id = mp4
                .tracks()
                .get(&metadata.video_track_id)
                .map(|track| {
                    let target_sample = mp4_sample_id_for_ticks(track, target_ticks);
                    mp4_sync_sample_at_or_before(track, target_sample)
                })
                .unwrap_or(1);
        }

        if next_sample_id > metadata.video_sample_count {
            if let Err(error) = decoder.finish() {
                let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                if state.epoch == local_epoch && !state.stopped {
                    state.seek_in_progress = false;
                    state.error = Some(format!("Could not finish native H.264 decoding: {error}"));
                    shared.wake.notify_all();
                }
                continue;
            }
            while let Some(native_frame) = decoder.try_next_frame() {
                if shared.is_interrupted(local_epoch) {
                    break;
                }
                match convert_decoded_video_frame(&video_io, &native_frame) {
                    Ok((frame, _)) => {
                        if let Some(target_ms) = seeking_target_ms {
                            if frame.timestamp_ms < target_ms {
                                last_preroll = Some(frame);
                            } else {
                                if frame.timestamp_ms > target_ms
                                    && let Some(preroll) = last_preroll.take()
                                    && !push_video_frame_with_backpressure(
                                        &shared,
                                        local_epoch,
                                        preroll,
                                        true,
                                    )
                                {
                                    break;
                                }
                                let mark = seeking_target_ms.take().is_some();
                                let _ = last_preroll.take();
                                if !push_video_frame_with_backpressure(
                                    &shared,
                                    local_epoch,
                                    frame,
                                    mark,
                                ) {
                                    break;
                                }
                            }
                        } else if !push_video_frame_with_backpressure(
                            &shared,
                            local_epoch,
                            frame,
                            false,
                        ) {
                            break;
                        }
                    }
                    Err(error) => {
                        let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                        if state.epoch == local_epoch && !state.stopped {
                            state.seek_in_progress = false;
                            state.error = Some(error);
                            shared.wake.notify_all();
                        }
                        break;
                    }
                }
            }
            if !shared.is_interrupted(local_epoch) {
                if seeking_target_ms.take().is_some()
                    && let Some(preroll) = last_preroll.take()
                {
                    let _ = push_video_frame_with_backpressure(&shared, local_epoch, preroll, true);
                }
                let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                if state.epoch == local_epoch && !state.stopped {
                    state.seek_in_progress = false;
                    state.eof = true;
                    shared.wake.notify_all();
                }
            }
            continue;
        }

        if shared.is_interrupted(local_epoch) {
            continue;
        }
        let sample_id = next_sample_id;
        next_sample_id += 1;
        let sample = match mp4.read_sample(metadata.video_track_id, sample_id) {
            Ok(Some(sample)) => sample,
            Ok(None) => continue,
            Err(error) => {
                let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                if state.epoch == local_epoch && !state.stopped {
                    state.seek_in_progress = false;
                    state.error = Some(format!("Could not read MP4 video sample: {error}"));
                    shared.wake.notify_all();
                }
                continue;
            }
        };
        if let Err(error) = decode_single_mp4_sample(
            sample_id,
            &sample,
            metadata.video_timescale,
            &mut last_packet_timestamp_ns,
            decoder.as_mut(),
        ) {
            let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
            if state.epoch == local_epoch && !state.stopped {
                state.seek_in_progress = false;
                state.error = Some(error);
                shared.wake.notify_all();
            }
            continue;
        }
        while let Some(native_frame) = decoder.try_next_frame() {
            if shared.is_interrupted(local_epoch) {
                break;
            }
            let (frame, _) = match convert_decoded_video_frame(&video_io, &native_frame) {
                Ok(converted) => converted,
                Err(error) => {
                    let mut state = shared.state.lock().expect("video prefetch mutex poisoned");
                    if state.epoch == local_epoch && !state.stopped {
                        state.seek_in_progress = false;
                        state.error = Some(error);
                        shared.wake.notify_all();
                    }
                    break;
                }
            };
            if let Some(target_ms) = seeking_target_ms {
                if frame.timestamp_ms < target_ms {
                    last_preroll = Some(frame);
                    continue;
                }
                if frame.timestamp_ms > target_ms
                    && let Some(preroll) = last_preroll.take()
                {
                    if !push_video_frame_with_backpressure(&shared, local_epoch, preroll, true) {
                        break;
                    }
                    seeking_target_ms = None;
                    if !push_video_frame_with_backpressure(&shared, local_epoch, frame, false) {
                        break;
                    }
                    continue;
                }
                seeking_target_ms = None;
                last_preroll = None;
                if !push_video_frame_with_backpressure(&shared, local_epoch, frame, true) {
                    break;
                }
            } else if !push_video_frame_with_backpressure(&shared, local_epoch, frame, false) {
                break;
            }
        }
    }
}

struct Mp4AacAudioSource {
    mp4: mp4::Mp4Reader<std::io::BufReader<std::fs::File>>,
    track_id: u32,
    timescale: u32,
    sample_count: u32,
    next_sample_id: u32,
    duration_ms: u64,
    decoder: Box<dyn StreamingPacketAudioDecoder>,
    staging: Vec<f32>,
    staging_offset: usize,
    pending_skip_frames: usize,
}

impl Mp4AacAudioSource {
    fn open(path: &PathBuf, track_id: u32) -> Result<Self, String> {
        let mp4 = open_mp4_reader(path)?;
        let (aac, sample_rate, timescale, mdhd_ticks, stts_ticks) = {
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
            (
                aac,
                sample_rate,
                track.timescale().max(1),
                track.trak.mdia.mdhd.duration,
                mp4_track_stts_duration_ticks(track),
            )
        };
        let sample_count = mp4
            .sample_count(track_id)
            .map_err(|error| format!("Could not inspect MP4 AAC samples: {error}"))?;
        let duration_ms =
            (u128::from(mdhd_ticks.max(stts_ticks)) * 1_000 / u128::from(timescale)) as u64;
        let config = AacAudioDecoderConfig {
            audio_object_type: aac.profile,
            sampling_frequency_index: aac.freq_index,
            channel_configuration: aac.chan_conf,
            sample_rate_hz: sample_rate,
        };
        let decoder = NativeMediaEngine::for_host()
            .audio_assets()
            .open_aac_packet_decoder(&config)?;

        let mut source = Self {
            mp4,
            track_id,
            timescale,
            sample_count,
            next_sample_id: 1,
            duration_ms,
            decoder,
            staging: Vec::new(),
            staging_offset: 0,
            pending_skip_frames: 0,
        };
        if !source.decode_next_sample_into_staging()? {
            return Err("MP4 AAC track contained no decodable samples".to_owned());
        }
        Ok(source)
    }

    fn decode_next_sample_into_staging(&mut self) -> Result<bool, String> {
        while self.next_sample_id <= self.sample_count {
            let sample_id = self.next_sample_id;
            self.next_sample_id += 1;
            let Some(sample) = self
                .mp4
                .read_sample(self.track_id, sample_id)
                .map_err(|error| format!("Could not read MP4 AAC sample: {error}"))?
            else {
                continue;
            };
            let decoded_len = {
                let decoded = self.decoder.decode_packet(
                    sample.start_time,
                    u64::from(sample.duration),
                    &sample.bytes,
                )?;
                self.staging.clear();
                self.staging.extend_from_slice(decoded);
                decoded.len()
            };
            let channels = usize::from(self.decoder.format().channels());
            if decoded_len == 0 || channels == 0 {
                continue;
            }
            let decoded_frames = decoded_len / channels;
            if self.pending_skip_frames >= decoded_frames {
                self.pending_skip_frames -= decoded_frames;
                self.staging.clear();
                continue;
            }
            self.staging_offset = self.pending_skip_frames * channels;
            self.pending_skip_frames = 0;
            return Ok(true);
        }
        Ok(false)
    }
}

impl StreamingAudioDecoder for Mp4AacAudioSource {
    fn info(&self) -> superiorteams_media_engine::AudioStreamInfo {
        superiorteams_media_engine::AudioStreamInfo {
            format: self.decoder.format(),
            duration_ms: self.duration_ms,
        }
    }

    fn read_interleaved(&mut self, output: &mut [f32]) -> Result<usize, String> {
        let channels = usize::from(self.decoder.format().channels());
        let max_samples = (output.len() / channels) * channels;
        if max_samples == 0 {
            return Ok(0);
        }
        let mut written = 0;
        while written < max_samples {
            if self.staging_offset < self.staging.len() {
                let available = self.staging.len() - self.staging_offset;
                let take = ((available.min(max_samples - written)) / channels) * channels;
                if take == 0 {
                    break;
                }
                output[written..written + take].copy_from_slice(
                    &self.staging[self.staging_offset..self.staging_offset + take],
                );
                self.staging_offset += take;
                written += take;
                continue;
            }
            if !self.decode_next_sample_into_staging()? {
                break;
            }
        }
        Ok(written)
    }

    fn seek_ms(&mut self, position_ms: u64) -> Result<u64, String> {
        let clamped_ms = if self.duration_ms > 0 {
            position_ms.min(self.duration_ms)
        } else {
            position_ms
        };
        self.staging.clear();
        self.staging_offset = 0;
        self.pending_skip_frames = 0;
        self.decoder.reset();

        if self.sample_count == 0 {
            self.next_sample_id = 1;
            return Ok(0);
        }
        let target_ticks = (u128::from(clamped_ms) * u128::from(self.timescale) / 1_000) as u64;
        let target_sample_id = self
            .mp4
            .tracks()
            .get(&self.track_id)
            .map(|track| mp4_sample_id_for_ticks(track, target_ticks))
            .unwrap_or(1);

        // Prime AAC MDCT overlap with one preceding packet when seeking past
        // the start, discarding that priming packet's output.
        if target_sample_id > 1 {
            self.next_sample_id = target_sample_id - 1;
            if let Ok(Some(priming)) = self.mp4.read_sample(self.track_id, self.next_sample_id) {
                let _ = self.decoder.decode_packet(
                    priming.start_time,
                    u64::from(priming.duration),
                    &priming.bytes,
                );
            }
        }
        self.next_sample_id = target_sample_id;
        Ok(clamped_ms)
    }
}

fn create_audio_playback(
    source: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<AudioPlayback, String> {
    let path = resolve_media_path(source)?;
    start_audio_playback_worker(
        move || {
            NativeMediaEngine::for_host()
                .audio_assets()
                .open_file_decoder(&path)
        },
        true,
        cancelled,
    )
}

fn start_audio_playback_worker<F>(
    open_source: F,
    start_playing: bool,
    cancelled: Arc<AtomicBool>,
) -> Result<AudioPlayback, String>
where
    F: FnOnce() -> Result<Box<dyn StreamingAudioDecoder>, String> + Send + 'static,
{
    if cancelled.load(Ordering::Acquire) {
        return Err("Audio preview cancelled".to_owned());
    }
    let position_frames = Arc::new(AtomicU64::new(0));
    let seek_epoch = Arc::new(AtomicU64::new(0));
    let playing = Arc::new(AtomicBool::new(start_playing));
    let finished = Arc::new(AtomicBool::new(false));
    let (commands, command_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let worker_position = position_frames.clone();
    let worker_seek_epoch = seek_epoch.clone();
    let worker_playing = playing.clone();
    let worker_finished = finished.clone();
    let worker_cancelled = cancelled.clone();
    let worker = thread::Builder::new()
        .name("superior-attachment-audio".into())
        .spawn(move || {
            run_attachment_audio_worker(
                open_source,
                start_playing,
                worker_cancelled,
                command_rx,
                ready_tx,
                worker_position,
                worker_seek_epoch,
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
        seek_epoch,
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

fn run_attachment_audio_worker<F>(
    open_source: F,
    start_playing: bool,
    cancelled: Arc<AtomicBool>,
    commands: mpsc::Receiver<AudioPlaybackCommand>,
    ready: mpsc::SyncSender<Result<(u32, u64), String>>,
    position_frames: Arc<AtomicU64>,
    seek_epoch: Arc<AtomicU64>,
    playing_state: Arc<AtomicBool>,
    finished_state: Arc<AtomicBool>,
) where
    F: FnOnce() -> Result<Box<dyn StreamingAudioDecoder>, String>,
{
    if cancelled.load(Ordering::Acquire) {
        let _ = ready.send(Err("Audio preview cancelled".to_owned()));
        return;
    }
    let mut source = match open_source() {
        Ok(source) => source,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if cancelled.load(Ordering::Acquire) {
        let _ = ready.send(Err("Audio preview cancelled".to_owned()));
        return;
    }
    let stream_info = source.info();
    let mut output = match open_attachment_audio_output() {
        Ok(output) => output,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut sample_rate = output.sample_rate();
    let mut channels = usize::from(output.channels());
    let Ok(target_format) = AudioFormat::new(sample_rate, output.channels()) else {
        output.stop();
        let _ = ready.send(Err(
            "Native audio output reported an invalid format".to_owned()
        ));
        return;
    };
    let mut converter = match StreamingAudioConverter::try_new(
        stream_info.format,
        target_format,
        AUDIO_STREAM_INPUT_FRAMES,
    ) {
        Ok(converter) => converter,
        Err(error) => {
            output.stop();
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let duration_ms = stream_info.duration_ms;
    let mut total_output_frames =
        (u128::from(duration_ms) * u128::from(sample_rate.max(1)) / 1_000) as u64;
    let mut max_submit_frames = output
        .maximum_frames_per_buffer()
        .min(AUDIO_OUTPUT_CHUNK_FRAMES)
        .max(1);
    let mut submit_buf = vec![0.0_f32; max_submit_frames * channels];
    let mut pending_samples = 0_usize;

    if ready.send(Ok((sample_rate, duration_ms))).is_err() {
        output.stop();
        return;
    }

    let mut cursor = 0_u64;
    let mut session_base_frame = 0_u64;
    let mut local_seek_epoch = 0_u64;
    let mut playing = start_playing;
    playing_state.store(playing, Ordering::Release);

    loop {
        let mut stop_requested = false;
        let mut latest_seek: Option<(u64, u64)> = None;
        while let Ok(command) = commands.try_recv() {
            match command {
                AudioPlaybackCommand::SetPlaying(value) => {
                    playing = value;
                    playing_state.store(value, Ordering::Release);
                }
                AudioPlaybackCommand::Seek(position_ms, epoch) => {
                    latest_seek = Some((position_ms, epoch));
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

        if let Some((position_ms, epoch)) = latest_seek {
            output.stop();
            pending_samples = 0;
            converter.reset();
            match source
                .seek_ms(position_ms)
                .and_then(|landed| open_attachment_audio_output().map(|out| (landed, out)))
            {
                Ok((landed_ms, replacement)) => {
                    output = replacement;
                    sample_rate = output.sample_rate();
                    channels = usize::from(output.channels());
                    if let Ok(new_target) = AudioFormat::new(sample_rate, output.channels())
                        && new_target != converter.target_format()
                        && let Ok(rebuilt) = StreamingAudioConverter::try_new(
                            stream_info.format,
                            new_target,
                            AUDIO_STREAM_INPUT_FRAMES,
                        )
                    {
                        converter = rebuilt;
                    }
                    total_output_frames =
                        (u128::from(duration_ms) * u128::from(sample_rate.max(1)) / 1_000) as u64;
                    max_submit_frames = output
                        .maximum_frames_per_buffer()
                        .min(AUDIO_OUTPUT_CHUNK_FRAMES)
                        .max(1);
                    let required_buf = max_submit_frames * channels;
                    if submit_buf.len() != required_buf {
                        submit_buf.resize(required_buf, 0.0);
                    }
                    let target =
                        (u128::from(landed_ms) * u128::from(sample_rate.max(1)) / 1_000) as u64;
                    let target = if total_output_frames > 0 {
                        target.min(total_output_frames)
                    } else {
                        target
                    };
                    local_seek_epoch = epoch;
                    session_base_frame = target;
                    cursor = target;
                    if local_seek_epoch == seek_epoch.load(Ordering::Acquire) {
                        position_frames.store(target, Ordering::Release);
                    }
                    let at_end = duration_ms > 0 && landed_ms >= duration_ms;
                    finished_state.store(at_end, Ordering::Release);
                    if at_end {
                        playing = false;
                        playing_state.store(false, Ordering::Release);
                    }
                }
                Err(_) => {
                    playing_state.store(false, Ordering::Release);
                    finished_state.store(true, Ordering::Release);
                    break;
                }
            }
        }

        let played = session_base_frame.saturating_add(output.frames_played());
        let clamped_played = if total_output_frames > 0 {
            played.min(total_output_frames)
        } else {
            played
        };
        if local_seek_epoch == seek_epoch.load(Ordering::Acquire) {
            position_frames.store(clamped_played, Ordering::Release);
        }

        if playing {
            if pending_samples == 0 && !converter.is_drained() {
                if let Err(_) = converter.fill_from(|buf| source.read_interleaved(buf)) {
                    finished_state.store(true, Ordering::Release);
                    playing_state.store(false, Ordering::Release);
                    playing = false;
                } else {
                    pending_samples = converter.convert_into(&mut submit_buf);
                    if pending_samples == 0 && !converter.is_eof() {
                        if let Err(_) = converter.fill_from(|buf| source.read_interleaved(buf)) {
                            finished_state.store(true, Ordering::Release);
                            playing_state.store(false, Ordering::Release);
                            playing = false;
                        } else {
                            pending_samples = converter.convert_into(&mut submit_buf);
                        }
                    }
                }
            }

            if pending_samples > 0 {
                if cursor.saturating_sub(played) < (max_submit_frames as u64 * 2) {
                    match output.try_submit(&submit_buf[..pending_samples]) {
                        Ok(()) => {
                            cursor += (pending_samples / channels) as u64;
                            pending_samples = 0;
                        }
                        Err(NativeAudioSubmitError::Backpressure) => {}
                        Err(NativeAudioSubmitError::Failed(error)) => {
                            eprintln!("[attachment-audio] native output submit failed: {error}");
                            finished_state.store(true, Ordering::Release);
                            playing_state.store(false, Ordering::Release);
                            playing = false;
                        }
                    }
                }
            } else if converter.is_drained() && played >= cursor {
                finished_state.store(true, Ordering::Release);
                playing_state.store(false, Ordering::Release);
                playing = false;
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
