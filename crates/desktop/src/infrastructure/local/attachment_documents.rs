use image::{AnimationDecoder, ImageDecoder};
use std::{
    fs::File,
    io::{Cursor, Read},
    sync::atomic::{AtomicBool, Ordering},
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

pub(crate) struct DecodedPdfPage {
    pub(crate) rgba: image::RgbaImage,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) struct DecodedGifFrame {
    pub(crate) rgba: image::RgbaImage,
    pub(crate) delay: Duration,
}

pub(crate) fn render_pdf_pages(
    source: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<DecodedPdfPage>, String> {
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
    let reduction = (PDF_MAX_DECODED_BYTES as f64 / nominal_bytes)
        .sqrt()
        .min(1.0) as f32;
    let cache = hayro::RenderCache::new();
    let mut rendered = Vec::with_capacity(page_count);
    let mut decoded_bytes = 0;
    for (page, (width, height, scale)) in pdf.pages().iter().zip(nominal) {
        check_cancelled(cancelled)?;
        let raster_scale = scale * reduction;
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
        rendered.push(DecodedPdfPage {
            rgba,
            width: (width * scale) as u32,
            height: (height * scale) as u32,
        });
    }
    if rendered.is_empty() {
        return Err("PDF has no renderable pages".to_owned());
    }
    Ok(rendered)
}

pub(crate) fn decode_gif_frames(
    source: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<DecodedGifFrame>, String> {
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
    limits.max_alloc = Some(GIF_MAX_DECODER_BYTES);
    decoder.set_limits(limits).map_err(gif_frame_error)?;
    let mut frames = decoder.into_frames();
    let mut decoded = Vec::new();
    let mut decoded_bytes = 0;
    let frame_bytes = pixel_bytes(width, height);
    loop {
        check_cancelled(cancelled)?;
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
        decoded.push(DecodedGifFrame {
            rgba: frame.into_buffer(),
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
    let path = super::attachment_file::resolve_media_path(source)?;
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

fn budget_error(kind: &str, metric: &str, limit: u64) -> String {
    if crate::startup_trace::enabled() {
        crate::startup_trace::event(
            "attachment_preview_budget_rejected",
            crate::startup_trace::generation(),
            "attachment-preview",
            &format!("kind={kind} metric={metric} limit={limit}"),
        );
    }
    "Attachment preview exceeded its resource budget".to_owned()
}
