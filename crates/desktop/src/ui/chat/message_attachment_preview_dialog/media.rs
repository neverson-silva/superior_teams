use super::MessageAttachmentPreviewDialog;
use crate::{infrastructure::local::attachment_documents, startup_trace};
use gpui::{AsyncApp, Context, RenderImage, Task, WeakEntity};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

static MEDIA_DECODE_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

pub(super) struct MediaLoad {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl MediaLoad {
    pub(super) fn spawn<T: Send + 'static>(
        path: String,
        decode: fn(&str, &AtomicBool) -> Result<T, String>,
        cx: &Context<MessageAttachmentPreviewDialog>,
        apply: impl FnOnce(
            &mut MessageAttachmentPreviewDialog,
            Result<T, String>,
            &mut Context<MessageAttachmentPreviewDialog>,
        ) + 'static,
    ) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let pending = cancelled.clone();
        let task = cx.spawn(
            async move |view: WeakEntity<MessageAttachmentPreviewDialog>, cx: &mut AsyncApp| {
                let Ok(slot) = MEDIA_DECODE_SLOT.acquire().await else {
                    return;
                };
                let decoding = pending.clone();
                let (result, _slot) = cx
                    .background_executor()
                    .spawn(async move {
                        let result =
                            check_cancelled(&decoding).and_then(|()| decode(&path, &decoding));
                        (result, slot)
                    })
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if view.visible && !view.closing && !pending.load(Ordering::Acquire) {
                        apply(view, result, cx);
                        cx.notify();
                    }
                });
            },
        );
        Self {
            cancelled,
            _task: task,
        }
    }
}

impl Drop for MediaLoad {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

pub(super) struct PdfPage {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) struct GifFrame {
    pub(super) image: Arc<RenderImage>,
    pub(super) delay: Duration,
}

pub(super) fn render_pdf_pages(
    source: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<PdfPage>, String> {
    attachment_documents::render_pdf_pages(source, cancelled).map(|pages| {
        pages
            .into_iter()
            .map(|page| PdfPage {
                image: into_render_image(page.rgba),
                width: page.width,
                height: page.height,
            })
            .collect()
    })
}

pub(super) fn decode_gif_frames(
    source: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<GifFrame>, String> {
    attachment_documents::decode_gif_frames(source, cancelled).map(|frames| {
        frames
            .into_iter()
            .map(|frame| GifFrame {
                image: into_render_image(frame.rgba),
                delay: frame.delay,
            })
            .collect()
    })
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Attachment preview cancelled".to_owned());
    }
    Ok(())
}

fn into_render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

pub(super) fn trace_buffers<'a>(
    event: &str,
    kind: &str,
    images: impl Iterator<Item = &'a Arc<RenderImage>>,
) {
    if !startup_trace::enabled() {
        return;
    }
    let (count, bytes) = images.fold((0, 0), |(count, bytes), image| {
        (count + 1, bytes + image.as_bytes(0).map_or(0, <[u8]>::len))
    });
    if count != 0 {
        startup_trace::event(
            event,
            startup_trace::generation(),
            "attachment-preview",
            &format!("kind={kind} buffers={count} pixel_bytes={bytes}"),
        );
    }
}
