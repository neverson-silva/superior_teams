use super::{MessageAttachmentPreviewDialog, resolve_media_path};
use crate::startup_trace;
use gpui::{AsyncApp, Context, RenderImage, Task, WeakEntity};
use image::{AnimationDecoder, ImageDecoder};
use std::{
    fs::File,
    io::{Cursor, Read},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const MIB: u64 = 1024 * 1024;
const PDF_MAX_ENCODED_BYTES: u64 = 64 * MIB;
const PDF_MAX_PAGES: usize = 256;
const PDF_MAX_EDGE: u32 = 1800;
const PDF_MAX_DECODED_BYTES: u64 = 128 * MIB;
const GIF_MAX_ENCODED_BYTES: u64 = 32 * MIB;
const GIF_MAX_FRAMES: usize = 1000;
const GIF_MAX_EDGE: u32 = 2048;
const GIF_MAX_DECODED_BYTES: u64 = 128 * MIB;
const GIF_MAX_DECODER_BYTES: u64 = 48 * MIB;

// Main and detached chat windows share this slot. A running worker holds it
// even when its dialog drops the task while a decoder call is in progress.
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
    use hayro::vello_cpu::peniko::ImageAlphaType;

    let bytes = read_media(source, "pdf", PDF_MAX_ENCODED_BYTES, cancelled)?;
    let pdf = hayro::hayro_syntax::Pdf::new(bytes)
        .map_err(|error| format!("Could not parse PDF: {error}"))?;
    check_cancelled(cancelled)?;
    let page_count = pdf.pages().len();
    if page_count > PDF_MAX_PAGES {
        return Err(budget_error("pdf", "pages", PDF_MAX_PAGES as u64));
    }

    let mut nominal = Vec::with_capacity(page_count);
    let mut nominal_bytes = 0.0;
    for page in pdf.pages().iter() {
        let (width, height) = page.render_dimensions();
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err("Invalid PDF page dimensions".to_owned());
        }
        let scale = (PDF_MAX_EDGE as f32 / width.max(height)).min(2.0);
        nominal_bytes += 4.0 * f64::from(width * scale) * f64::from(height * scale);
        nominal.push((width, height, scale));
    }
    // Scale longer documents uniformly within the raster budget. Keep the
    // original display geometry so page scrolling and zoom behave the same.
    let reduction = (PDF_MAX_DECODED_BYTES as f64 / nominal_bytes)
        .sqrt()
        .min(1.0) as f32;
    let cache = hayro::RenderCache::new();
    let mut rendered = Vec::with_capacity(page_count);
    let mut decoded_bytes = 0;
    for (page, (width, height, scale)) in pdf.pages().iter().zip(nominal) {
        check_cancelled(cancelled)?;
        let raster_scale = scale * reduction;
        // Match Hayro's truncation before it allocates the render target.
        let raster_width = (width * raster_scale) as u32;
        let raster_height = (height * raster_scale) as u32;
        if raster_width == 0 || raster_height == 0 {
            continue;
        }
        if raster_width > PDF_MAX_EDGE || raster_height > PDF_MAX_EDGE {
            return Err(budget_error("pdf", "raster_edge", PDF_MAX_EDGE.into()));
        }
        decoded_bytes += pixel_bytes(raster_width, raster_height);
        if decoded_bytes > PDF_MAX_DECODED_BYTES {
            return Err(budget_error("pdf", "decoded_bytes", PDF_MAX_DECODED_BYTES));
        }
        let pixmap = hayro::render(
            page,
            &cache,
            &hayro::hayro_interpret::InterpreterSettings::default(),
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings {
                x_scale: raster_scale,
                y_scale: raster_scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        );
        check_cancelled(cancelled)?;
        let bytes = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
        let rgba = image::RgbaImage::from_raw(raster_width, raster_height, bytes)
            .ok_or_else(|| "Hayro returned an invalid page buffer".to_owned())?;
        rendered.push(PdfPage {
            image: into_render_image(rgba),
            width: (width * scale) as u32,
            height: (height * scale) as u32,
        });
    }
    if rendered.is_empty() {
        return Err("PDF has no renderable pages".to_owned());
    }
    Ok(rendered)
}

pub(super) fn decode_gif_frames(
    source: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<GifFrame>, String> {
    let bytes = read_media(source, "gif", GIF_MAX_ENCODED_BYTES, cancelled)?;
    let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .map_err(|error| format!("Could not decode GIF: {error}"))?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > GIF_MAX_EDGE || height > GIF_MAX_EDGE {
        return Err(budget_error("gif", "canvas_edge", GIF_MAX_EDGE.into()));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(GIF_MAX_EDGE);
    limits.max_image_height = Some(GIF_MAX_EDGE);
    // image retains a canvas and can allocate a subframe plus composited output.
    let frame_bytes = pixel_bytes(width, height);
    limits.max_alloc = Some(GIF_MAX_DECODER_BYTES);
    decoder.set_limits(limits).map_err(gif_frame_error)?;
    let mut frames = decoder.into_frames();
    let mut decoded = Vec::new();
    let mut decoded_bytes = 0;
    loop {
        check_cancelled(cancelled)?;
        // One extra frame can be decoded to distinguish a file at the limit
        // from an over-budget file. It is covered by the decoder's scratch limit.
        let Some(frame) = frames.next() else {
            break;
        };
        check_cancelled(cancelled)?;
        let frame = frame.map_err(gif_frame_error)?;
        if decoded.len() == GIF_MAX_FRAMES {
            return Err(budget_error("gif", "frames", GIF_MAX_FRAMES as u64));
        }
        decoded_bytes += frame_bytes;
        if decoded_bytes > GIF_MAX_DECODED_BYTES {
            return Err(budget_error("gif", "decoded_bytes", GIF_MAX_DECODED_BYTES));
        }
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let delay_ms = numerator
            .checked_div(denominator)
            .unwrap_or(numerator)
            .max(10);
        decoded.push(GifFrame {
            image: into_render_image(frame.into_buffer()),
            delay: Duration::from_millis(delay_ms.into()),
        });
    }
    if decoded.is_empty() {
        return Err("GIF has no frames".to_owned());
    }
    Ok(decoded)
}

fn gif_frame_error(error: image::ImageError) -> String {
    match error {
        image::ImageError::Limits(_) => {
            budget_error("gif", "decoder_limits", GIF_MAX_DECODER_BYTES)
        }
        _ => format!("Could not decode GIF frame: {error}"),
    }
}

fn read_media(
    source: &str,
    kind: &str,
    limit: u64,
    cancelled: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let path = resolve_media_path(source)?;
    let metadata = path
        .metadata()
        .map_err(|error| format!("Could not inspect {kind}: {error}"))?;
    if !metadata.is_file() {
        return Err("Preview requires a regular file".to_owned());
    }
    let mut file = File::open(path).map_err(|error| format!("Could not open {kind}: {error}"))?;
    let byte_count = file
        .metadata()
        .map_err(|error| format!("Could not inspect {kind}: {error}"))?
        .len();
    if byte_count > limit {
        return Err(budget_error(kind, "encoded_bytes", limit));
    }
    check_cancelled(cancelled)?;
    let mut bytes = vec![0; byte_count as usize];
    for chunk in bytes.chunks_mut(64 * 1024) {
        check_cancelled(cancelled)?;
        file.read_exact(chunk)
            .map_err(|error| format!("Could not read {kind}: {error}"))?;
    }
    if file
        .read(&mut [0])
        .map_err(|error| format!("Could not read {kind}: {error}"))?
        != 0
    {
        return Err("Preview file changed while reading".to_owned());
    }
    check_cancelled(cancelled)?;
    Ok(bytes)
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Attachment preview cancelled".to_owned());
    }
    Ok(())
}

fn pixel_bytes(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) * 4
}

fn into_render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

fn budget_error(kind: &str, metric: &str, limit: u64) -> String {
    if startup_trace::enabled() {
        startup_trace::event(
            "attachment_preview_budget_rejected",
            startup_trace::generation(),
            "attachment-preview",
            &format!("kind={kind} metric={metric} limit={limit}"),
        );
    }
    "Attachment preview exceeded its resource budget".to_owned()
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
