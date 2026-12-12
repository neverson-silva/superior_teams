use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use gpui::{
    App, AppContext as _, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, Window, hash,
};

/// Bounded LRU implementation of [`gpui::ImageCache`] that unloads evicted
/// [`RenderImage`]s from both CPU memory and the GPUI window sprite atlas via
/// `cx.drop_image`, avoiding unbounded growth in global `App::loading_assets`.
pub(crate) struct BoundedLruImageCache {
    entries: HashMap<u64, ImageCacheItem>,
    order: VecDeque<u64>,
    max_entries: usize,
}

impl BoundedLruImageCache {
    pub fn new(max_entries: usize, cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| Self {
            entries: HashMap::with_capacity(max_entries.min(64)),
            order: VecDeque::with_capacity(max_entries.min(64)),
            max_entries: max_entries.max(1),
        });
        cx.observe_release(&entity, |cache, cx| {
            cache.clear(None, cx);
        })
        .detach();
        entity
    }

    pub fn load_resource(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        if self.entries.contains_key(&key) {
            if self.order.back().copied() != Some(key) {
                self.order.retain(|existing| *existing != key);
                self.order.push_back(key);
            }
            return self
                .entries
                .get(&key)
                .and_then(|item| item.use_image(window));
        }

        let item = ImageCacheItem::new(resource, cx);
        self.entries.insert(key, item);
        self.order.push_back(key);
        while self.entries.len() > self.max_entries {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest)
                && let Some(Ok(image)) = evicted.get()
            {
                cx.drop_image(image, Some(window));
            }
        }
        self.entries
            .get(&key)
            .and_then(|item| item.use_image(window))
    }

    pub fn remove_resource(
        &mut self,
        resource: &Resource,
        window: Option<&mut Window>,
        cx: &mut App,
    ) {
        let key = hash(resource);
        self.order.retain(|existing| *existing != key);
        if let Some(item) = self.entries.remove(&key)
            && let Some(Ok(image)) = item.get()
        {
            cx.drop_image(image, window);
        }
    }

    pub fn clear(&mut self, window: Option<&mut Window>, cx: &mut App) {
        self.order.clear();
        let drained = std::mem::take(&mut self.entries);
        match window {
            Some(window) => {
                for (_, item) in drained {
                    if let Some(Ok(image)) = item.get() {
                        cx.drop_image(image, Some(window));
                    }
                }
            }
            None => {
                for (_, item) in drained {
                    if let Some(Ok(image)) = item.get() {
                        cx.drop_image(image, None);
                    }
                }
            }
        }
    }
}

impl ImageCache for BoundedLruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.load_resource(resource, window, cx)
    }
}
