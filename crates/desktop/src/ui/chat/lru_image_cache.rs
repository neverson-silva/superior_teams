use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext as _, Entity, EntityId, Global, ImageCache, ImageCacheError, ImageCacheItem,
    RenderImage, Resource, Window, hash,
};
use image::{ImageFormat, ImageReader, imageops::FilterType};

const MEBIBYTE: u64 = 1024 * 1024;
const DECODED_IMAGE_BUDGET_BYTES: u64 = 48 * MEBIBYTE;
const MAX_CACHE_ENTRIES: usize = 256;
const KEEP_RECENT: Duration = Duration::from_secs(10);
const PREVIEW_MAX_EDGE: u32 = 720;
const MAX_SOURCE_IMAGE_EDGE: u32 = 32_768;
const MAX_SOURCE_IMAGE_ALLOCATION: u64 = 128 * MEBIBYTE;

/// Every chat window shares this store so the pixel budget applies to the whole
/// app instead of multiplying by the number of detached conversation windows.
struct SharedImageCache(Entity<ImageCacheStore>);

impl Global for SharedImageCache {}

/// A GPUI image-cache handle. Handles can remain local to a view for image
/// tracing, while the decoded images and byte budget are shared process-wide.
pub(crate) struct BoundedLruImageCache {
    shared: Entity<ImageCacheStore>,
    trace_sidebar: bool,
}

#[derive(Default)]
struct ImageCacheStore {
    entries: HashMap<u64, Entry>,
    order: VecDeque<u64>,
    decoded_bytes: u64,
}

struct Entry {
    pixels: Pixels,
    last_use: Instant,
    bytes: u64,
}

enum Pixels {
    Item(ImageCacheItem),
    Decoding { waiting: Vec<EntityId> },
    Decoded(Arc<RenderImage>),
    Failed(ImageCacheError),
}

enum PreviewDecode {
    Ready(RenderImage),
    UseGpuiLoader,
    Failed(ImageCacheError),
}

impl BoundedLruImageCache {
    pub fn new(_max_entries: usize, cx: &mut App) -> Entity<Self> {
        Self::create(false, cx)
    }

    pub(super) fn new_sidebar(_max_entries: usize, cx: &mut App) -> Entity<Self> {
        Self::create(crate::startup_trace::enabled(), cx)
    }

    fn create(trace_sidebar: bool, cx: &mut App) -> Entity<Self> {
        let shared = match cx.try_global::<SharedImageCache>() {
            Some(shared) => shared.0.clone(),
            None => {
                let store = cx.new(|_| ImageCacheStore::default());
                cx.set_global(SharedImageCache(store.clone()));
                cx.observe_release(&store, |store, cx| store.clear(None, cx))
                    .detach();
                store
            }
        };
        cx.new(|_| Self {
            shared,
            trace_sidebar,
        })
    }

    pub fn load_resource(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let shared = self.shared.clone();
        shared.update(cx, |store, cx| {
            store.load_resource(resource, &shared, window, cx)
        })
    }

    /// Start loading a small set of likely-to-be-used resources without
    /// subscribing the current view to each completion. The shared LRU still
    /// owns the decoded images and enforces the app-wide entry and byte limits.
    pub fn prefetch_resource(&mut self, resource: &Resource, cx: &mut App) {
        let shared = self.shared.clone();
        shared.update(cx, |store, cx| store.prefetch_resource(resource, cx));
    }

    /// Returns true after a resource has either loaded or failed. A missing
    /// entry is not ready, which lets a visible image grid show its loading
    /// indicator before the first paint starts the regular image load.
    pub fn is_resource_ready(&self, resource: &Resource, cx: &App) -> bool {
        let shared = self.shared.read(cx);
        shared
            .entries
            .get(&hash(resource))
            .is_some_and(|entry| match &entry.pixels {
                Pixels::Item(item) => item.get().is_some(),
                Pixels::Decoding { .. } => false,
                Pixels::Decoded(_) | Pixels::Failed(_) => true,
            })
    }

    pub fn remove_resource(
        &mut self,
        resource: &Resource,
        window: Option<&mut Window>,
        cx: &mut App,
    ) {
        let shared = self.shared.clone();
        shared.update(cx, |store, cx| store.remove_resource(resource, window, cx));
    }
}

impl ImageCacheStore {
    fn prefetch_resource(&mut self, resource: &Resource, cx: &mut App) {
        let key = hash(resource);
        if self.entries.contains_key(&key) {
            self.touch(key, Instant::now());
            return;
        }

        self.entries.insert(
            key,
            Entry {
                pixels: Pixels::Item(ImageCacheItem::new(resource, cx)),
                last_use: Instant::now(),
                bytes: 0,
            },
        );
        self.order.push_back(key);
        self.trim(Instant::now(), None, cx);
    }

    fn load_resource(
        &mut self,
        resource: &Resource,
        shared: &Entity<Self>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        if !self.entries.contains_key(&key) {
            let now = Instant::now();
            let preview_path = match resource {
                Resource::Path(path) => Some(path.clone()),
                _ => None,
            };
            let pixels = if preview_path.is_some() {
                Pixels::Decoding {
                    waiting: Vec::new(),
                }
            } else {
                Pixels::Item(ImageCacheItem::new(resource, cx))
            };
            self.entries.insert(
                key,
                Entry {
                    pixels,
                    last_use: now,
                    bytes: 0,
                },
            );
            self.order.push_back(key);
            if let Some(path) = preview_path {
                start_preview(shared, key, path, cx);
            }
        } else {
            self.touch(key, Instant::now());
        }

        let (result, needs_processing) = {
            let entry = self.entries.get_mut(&key)?;
            entry.last_use = Instant::now();
            match &mut entry.pixels {
                Pixels::Item(item) => (item.use_image(window), true),
                Pixels::Decoding { waiting } => {
                    let view = window.current_view();
                    if !waiting.contains(&view) {
                        waiting.push(view);
                    }
                    (None, false)
                }
                Pixels::Decoded(image) => (Some(Ok(image.clone())), false),
                Pixels::Failed(error) => (Some(Err(error.clone())), false),
            }
        };

        if needs_processing && let Some(Ok(image)) = result.as_ref() {
            let bytes = decoded_image_bytes(image);
            if let Some(entry) = self.entries.get_mut(&key) {
                self.decoded_bytes = self
                    .decoded_bytes
                    .saturating_sub(entry.bytes)
                    .saturating_add(bytes);
                entry.bytes = bytes;
                entry.pixels = Pixels::Decoded(image.clone());
            }
            self.trim(Instant::now(), Some(window), cx);
            return Some(Ok(image.clone()));
        }

        self.trim(Instant::now(), Some(window), cx);
        result
    }

    fn finish_preview(&mut self, key: u64, path: Arc<Path>, decoded: PreviewDecode, cx: &mut App) {
        let Some(entry) = self.entries.get_mut(&key) else {
            return;
        };
        let waiting = match std::mem::replace(
            &mut entry.pixels,
            Pixels::Failed(ImageCacheError::Asset("Image preview unavailable".into())),
        ) {
            Pixels::Decoding { waiting } => waiting,
            pixels => {
                entry.pixels = pixels;
                return;
            }
        };

        match decoded {
            PreviewDecode::Ready(image) => {
                let image = Arc::new(image);
                entry.bytes = decoded_image_bytes(&image);
                entry.pixels = Pixels::Decoded(image);
                entry.last_use = Instant::now();
                self.decoded_bytes = self.decoded_bytes.saturating_add(entry.bytes);
            }
            PreviewDecode::UseGpuiLoader => {
                entry.pixels = Pixels::Item(ImageCacheItem::new(&Resource::Path(path), cx));
            }
            PreviewDecode::Failed(error) => {
                entry.pixels = Pixels::Failed(error);
            }
        }
        for view in waiting {
            cx.notify(view);
        }
        self.trim(Instant::now(), None, cx);
    }

    fn touch(&mut self, key: u64, now: Instant) {
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_use = now;
        }
        if self.order.back().copied() != Some(key) {
            self.order.retain(|existing| *existing != key);
            self.order.push_back(key);
        }
    }

    fn trim(&mut self, now: Instant, mut window: Option<&mut Window>, cx: &mut App) {
        while self.entries.len() > MAX_CACHE_ENTRIES {
            let Some(key) = self.order.front().copied() else {
                break;
            };
            self.evict(key, window.as_deref_mut(), cx);
        }

        let mut keys = self.order.iter().copied().collect::<Vec<_>>();
        for key in keys.drain(..) {
            if self.decoded_bytes <= DECODED_IMAGE_BUDGET_BYTES {
                break;
            }
            let Some(entry) = self.entries.get(&key) else {
                continue;
            };
            if now.duration_since(entry.last_use) < KEEP_RECENT {
                break;
            }
            self.evict(key, window.as_deref_mut(), cx);
        }
    }

    fn evict(&mut self, key: u64, window: Option<&mut Window>, cx: &mut App) {
        self.order.retain(|existing| *existing != key);
        let Some(entry) = self.entries.remove(&key) else {
            return;
        };
        self.decoded_bytes = self.decoded_bytes.saturating_sub(entry.bytes);
        match entry.pixels {
            Pixels::Item(item) => {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, window);
                }
            }
            Pixels::Decoded(image) => cx.drop_image(image, window),
            Pixels::Decoding { .. } | Pixels::Failed(_) => {}
        }
    }

    fn remove_resource(&mut self, resource: &Resource, window: Option<&mut Window>, cx: &mut App) {
        self.evict(hash(resource), window, cx);
    }

    fn clear(&mut self, _window: Option<&mut Window>, cx: &mut App) {
        let entries = std::mem::take(&mut self.entries);
        self.order.clear();
        self.decoded_bytes = 0;
        for (_, entry) in entries {
            match entry.pixels {
                Pixels::Item(item) => {
                    if let Some(Ok(image)) = item.get() {
                        cx.drop_image(image, None);
                    }
                }
                Pixels::Decoded(image) => cx.drop_image(image, None),
                Pixels::Decoding { .. } | Pixels::Failed(_) => {}
            }
        }
    }
}

fn start_preview(shared: &Entity<ImageCacheStore>, key: u64, path: Arc<Path>, cx: &mut App) {
    static PREVIEW_DECODE_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

    let images = shared.downgrade();
    cx.spawn(async move |cx| {
        let Ok(_slot) = PREVIEW_DECODE_SLOT.acquire().await else {
            return;
        };
        let source = path.clone();
        let decoded = cx
            .background_executor()
            .spawn(async move { decode_preview(&source) })
            .await;
        images
            .update(cx, |images, cx| {
                images.finish_preview(key, path, decoded, cx)
            })
            .ok();
    })
    .detach();
}

fn decode_preview(path: &Path) -> PreviewDecode {
    let reader = match ImageReader::open(path) {
        Ok(reader) => match reader.with_guessed_format() {
            Ok(reader) => reader,
            Err(_) => return PreviewDecode::UseGpuiLoader,
        },
        Err(error) => {
            return PreviewDecode::Failed(ImageCacheError::Io(Arc::new(error)));
        }
    };
    if !matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)) {
        return PreviewDecode::UseGpuiLoader;
    }

    let mut reader = reader;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_SOURCE_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_SOURCE_IMAGE_ALLOCATION);
    reader.limits(limits);
    let decoded = match reader.decode() {
        Ok(image) => image,
        Err(error) => {
            return PreviewDecode::Failed(ImageCacheError::Image(Arc::new(error)));
        }
    };
    let scaled = if decoded.width().max(decoded.height()) > PREVIEW_MAX_EDGE {
        decoded.resize(PREVIEW_MAX_EDGE, PREVIEW_MAX_EDGE, FilterType::Triangle)
    } else {
        decoded
    };
    let mut pixels = scaled.to_rgba8();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    PreviewDecode::Ready(RenderImage::new(vec![image::Frame::new(pixels)]))
}

fn decoded_image_bytes(image: &RenderImage) -> u64 {
    (0..image.frame_count())
        .map(|frame| image.as_bytes(frame).map_or(0, |bytes| bytes.len() as u64))
        .sum()
}

impl ImageCache for BoundedLruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let result = self.load_resource(resource, window, cx);
        if self.trace_sidebar {
            let state = match &result {
                Some(Ok(_)) => "state=ready",
                Some(Err(_)) => "state=failed",
                None => "state=pending",
            };
            crate::startup_trace::event(
                "sidebar_image_asset",
                crate::startup_trace::generation(),
                "gpui",
                state,
            );
        }
        result
    }
}
