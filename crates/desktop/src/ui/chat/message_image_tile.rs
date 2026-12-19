use super::message_content_view::ProtectedMessageImageRequest;
use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{
    AnyElement, App, Context, ImageSource, ObjectFit, RenderOnce, SharedString, Window, div, img,
    prelude::*, px, rgb,
};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// What an empty tile shows while it has no decodable source, mirroring the
/// Empty states for protected media whose source is loading or unavailable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EmptyTileState {
    Blank,
    Loading,
    Unavailable,
}

pub struct MessageImageTile {
    pub theme: Theme,
    pub locale: Locale,
    pub source_url: String,
    pub alt_text: String,
    pub gallery: Vec<String>,
    pub is_gallery: bool,
    pub gallery_index: usize,
}
impl MessageImageTile {
    pub fn render(&self) -> AnyElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.message_image_tile.render_fn_1");
        self.render_with_dimensions(0, 0)
    }

    pub(super) fn render_cached_preview(
        &self,
        image_cache: gpui::Entity<super::lru_image_cache::BoundedLruImageCache>,
        animate: bool,
        width: f32,
        height: f32,
    ) -> AnyElement {
        let theme = self.theme;
        let fallback_text = if self.alt_text.trim().is_empty() {
            tr(
                self.locale,
                "message-content.imageUnavailable",
                "Imagem indisponível",
            )
        } else {
            self.alt_text.clone().into()
        };
        let fallback: Rc<dyn Fn() -> AnyElement> =
            Rc::new(move || image_unavailable_fallback(theme, fallback_text.clone()));
        CachedMessageImageTile {
            tile: MessageImageTile {
                theme: self.theme,
                locale: self.locale,
                source_url: self.source_url.clone(),
                alt_text: self.alt_text.clone(),
                gallery: self.gallery.clone(),
                is_gallery: self.is_gallery,
                gallery_index: self.gallery_index,
            },
            empty_state: EmptyTileState::Blank,
            natural_width: 0,
            natural_height: 0,
            target_size: Some((width, height)),
            image_cache: Some(image_cache),
            animate,
            show_playback_control: false,
            fallback,
        }
        .into_any_element()
    }

    /// Render the QML tile size rules using the dimensions stored in the
    /// message block, falling back to the dimensions decoded by `gpui::img`.
    pub fn render_with_dimensions(&self, natural_width: u32, natural_height: u32) -> AnyElement {
        let locale = self.locale;
        let theme = self.theme;
        let unavailable_text = if self.alt_text.trim().is_empty() {
            tr(
                locale,
                "message-content.imageUnavailable",
                "Imagem indisponível",
            )
        } else {
            self.alt_text.clone().into()
        };
        self.render_with_dimensions_and_fallback(
            natural_width,
            natural_height,
            EmptyTileState::Blank,
            None,
            None,
            move || image_unavailable_fallback(theme, unavailable_text.clone()),
        )
    }

    fn render_with_dimensions_and_fallback(
        &self,
        natural_width: u32,
        natural_height: u32,
        empty_state: EmptyTileState,
        animated: Option<(AnyElement, AnyElement)>,
        target_size: Option<(f32, f32)>,
        fallback: impl Fn() -> AnyElement + 'static,
    ) -> AnyElement {
        let locale = self.locale;
        let theme = self.theme;
        let gallery = self.is_gallery || self.gallery.len() > 1;
        let (tile_width, tile_height) = target_size.unwrap_or_else(|| {
            if gallery {
                tile_size(natural_width, natural_height, 128., 112., 112., 84.)
            } else {
                tile_size(natural_width, natural_height, 320., 240., 224., 126.)
            }
        });
        let source_url = self.source_url.clone();
        let uses_builtin_image = animated.is_none() && !source_url.is_empty();
        div()
            .id(SharedString::from(format!(
                "message-image-tile-{}",
                self.gallery_index
            )))
            .relative()
            .flex()
            .w(px(tile_width))
            .h(px(tile_height))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("surface3"))
            .overflow_hidden()
            .when(uses_builtin_image, |element| {
                element.child(
                    img(image_source(&source_url))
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
                        .with_fallback(fallback),
                )
            })
            .when_some(animated, |element, (frame, control)| {
                element.group("gif-image-tile").child(frame).child(control)
            })
            // Protected message images arrive through the cache populated by the
            // shell, so a missing source can still be waiting on that request.
            .when(
                source_url.is_empty() && empty_state == EmptyTileState::Loading,
                |element| {
                    element.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(18.))
                            .text_color(rgb(theme.muted))
                            .child("…"),
                    )
                },
            )
            .when(
                source_url.is_empty() && empty_state == EmptyTileState::Unavailable,
                |element| {
                    let unavailable_text = if self.alt_text.trim().is_empty() {
                        tr(
                            locale,
                            "message-content.imageUnavailable",
                            "Imagem indisponível",
                        )
                    } else {
                        self.alt_text.clone().into()
                    };
                    element.child(image_unavailable_fallback(theme, unavailable_text))
                },
            )
            .into_any_element()
    }

    pub fn render_with_protected_retry<T: 'static>(
        &self,
        cx: &Context<T>,
        natural_width: u32,
        natural_height: u32,
        failed: bool,
        request: Option<ProtectedMessageImageRequest>,
        on_retry: impl Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>) + 'static,
    ) -> AnyElement {
        self.render_with_protected_retry_in_cache(
            cx,
            natural_width,
            natural_height,
            failed,
            request,
            None,
            on_retry,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_with_protected_retry_in_cache<T: 'static>(
        &self,
        cx: &Context<T>,
        natural_width: u32,
        natural_height: u32,
        failed: bool,
        request: Option<ProtectedMessageImageRequest>,
        image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
        on_retry: impl Fn(&mut T, ProtectedMessageImageRequest, &mut Context<T>) + 'static,
    ) -> AnyElement {
        let locale = self.locale;
        let theme = self.theme;
        let retry_resource = image_resource(&self.source_url);
        let retry_cache = image_cache.clone();
        let asset_retry: Rc<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App)> =
            Rc::new(cx.listener({
                let retry_resource = retry_resource.clone();
                let retry_cache = retry_cache.clone();
                move |_, _, _, cx| {
                    schedule_image_asset_retry(retry_resource.clone(), retry_cache.clone(), cx);
                    cx.stop_propagation();
                }
            }));
        let fallback_retry = asset_retry.clone();
        let gallery_index = self.gallery_index;
        let unavailable_text = if self.alt_text.trim().is_empty() {
            tr(
                locale,
                "message-content.imageUnavailable",
                "Imagem indisponível",
            )
        } else {
            self.alt_text.clone().into()
        };
        let fallback: Rc<dyn Fn() -> AnyElement> = Rc::new(move || {
            let retry_action = fallback_retry.clone();
            let mut fallback = div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(unavailable_text.clone());
            if !failed {
                fallback = fallback.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .right(px(0.))
                        .bottom(px(0.))
                        .flex()
                        .justify_center()
                        .p(px(4.))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "message-image-retry-{}",
                                    gallery_index
                                )))
                                .px(px(7.))
                                .py(px(4.))
                                .rounded(px(4.))
                                .bg(rgb(theme.background))
                                .text_size(px(9.))
                                .text_color(rgb(theme.text))
                                .cursor_pointer()
                                .child(tr(locale, "message-content.retry", "Tentar novamente"))
                                .on_click(move |event, window, cx| {
                                    retry_action(event, window, cx);
                                }),
                        ),
                );
            }
            fallback.into_any_element()
        });
        let empty_state = if failed {
            EmptyTileState::Unavailable
        } else if request.is_some() {
            EmptyTileState::Loading
        } else {
            EmptyTileState::Blank
        };
        let tile = CachedMessageImageTile {
            empty_state,
            tile: MessageImageTile {
                theme: self.theme,
                locale: self.locale,
                source_url: self.source_url.clone(),
                alt_text: self.alt_text.clone(),
                gallery: self.gallery.clone(),
                is_gallery: self.is_gallery,
                gallery_index: self.gallery_index,
            },
            natural_width,
            natural_height,
            target_size: None,
            image_cache: image_cache.clone(),
            animate: true,
            show_playback_control: true,
            fallback,
        }
        .into_any_element();
        let (Some(request), true) = (request, failed) else {
            return tile;
        };
        let protected_retry: Rc<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App)> =
            Rc::new(cx.listener(move |this, _, _, cx| {
                on_retry(this, request.clone(), cx);
                schedule_image_asset_retry(retry_resource.clone(), image_cache.clone(), cx);
                cx.stop_propagation();
            }));
        div()
            .relative()
            .child(tile)
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .right(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .justify_center()
                    .p(px(4.))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "message-image-retry-{}",
                                self.gallery_index
                            )))
                            .px(px(7.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .bg(rgb(theme.background))
                            .text_size(px(9.))
                            .text_color(rgb(theme.text))
                            .cursor_pointer()
                            .child(tr(locale, "message-content.retry", "Tentar novamente"))
                            .on_click(move |event, window, cx| {
                                protected_retry(event, window, cx);
                            }),
                    ),
            )
            .into_any_element()
    }
}

fn image_unavailable_fallback(theme: Theme, text: SharedString) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px(px(8.))
        .text_size(px(11.))
        .text_color(rgb(theme.muted))
        .text_center()
        .child(text)
        .into_any_element()
}

fn schedule_image_asset_retry<T: 'static>(
    resource: Option<gpui::Resource>,
    image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
    cx: &mut Context<T>,
) {
    if let Some(resource) = resource {
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let _ = view.update(cx, |_, cx| {
                if let Some(cache) = image_cache {
                    cache.update(cx, |cache, cx| cache.remove_resource(&resource, None, cx));
                }
                cx.remove_asset::<gpui::ImgResourceLoader>(&resource);
                cx.notify();
            });
        })
        .detach();
    }
}

#[derive(gpui::IntoElement)]
struct CachedMessageImageTile {
    tile: MessageImageTile,
    empty_state: EmptyTileState,
    natural_width: u32,
    natural_height: u32,
    target_size: Option<(f32, f32)>,
    image_cache: Option<gpui::Entity<super::lru_image_cache::BoundedLruImageCache>>,
    animate: bool,
    show_playback_control: bool,
    fallback: Rc<dyn Fn() -> AnyElement>,
}

impl RenderOnce for CachedMessageImageTile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl gpui::IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.chat.message_image_tile.CachedMessageImageTile",
        );
        let mut natural_width = self.natural_width;
        let mut natural_height = self.natural_height;
        let image = image_resource(&self.tile.source_url)
            .and_then(|resource| match &self.image_cache {
                Some(cache) => {
                    cache.update(cx, |cache, cx| cache.load_resource(&resource, window, cx))
                }
                None => window.use_asset::<gpui::ImgResourceLoader>(&resource, cx),
            })
            .and_then(Result::ok)
            .filter(|image| image.frame_count() > 0);
        if let Some(image) = &image {
            let size = image.size(0);
            if natural_width == 0 {
                natural_width = size.width.0.max(0) as u32;
            }
            if natural_height == 0 {
                natural_height = size.height.0.max(0) as u32;
            }
        }
        let animated = image.filter(|image| image.frame_count() > 1).map(|image| {
            render_gif_tile(
                image,
                self.tile.theme,
                self.tile.locale,
                self.animate,
                self.show_playback_control,
                window,
                cx,
            )
        });
        let fallback = self.fallback;
        self.tile.render_with_dimensions_and_fallback(
            natural_width,
            natural_height,
            self.empty_state,
            animated,
            self.target_size,
            move || fallback(),
        )
    }
}

struct GifPlayback {
    frame: usize,
    playing: bool,
    last_frame: Option<Instant>,
}

fn render_gif_tile(
    image: Arc<gpui::RenderImage>,
    theme: Theme,
    locale: Locale,
    animate: bool,
    show_playback_control: bool,
    window: &mut Window,
    cx: &mut App,
) -> (AnyElement, AnyElement) {
    // GPUI's Img drives its frame clock internally and has no pause API. Use
    // the same cached RenderImage and atlas, choosing the visible frame here.
    let playback = window.use_keyed_state("gif-thumbnail-playback", cx, |_, _| GifPlayback {
        frame: 0,
        playing: animate,
        last_frame: None,
    });
    let reduce_motion = cx.reduce_motion();
    let (frame, playing) = playback.update(cx, |state, _| {
        state.frame = state.frame.min(image.frame_count() - 1);
        if state.playing != animate {
            state.playing = animate;
            state.last_frame = None;
            if !animate {
                state.frame = 0;
            }
        }
        if state.playing && !reduce_motion {
            let now = Instant::now();
            let began = state.last_frame.get_or_insert(now);
            if now.duration_since(*began) >= Duration::from(image.delay(state.frame)) {
                state.frame = (state.frame + 1) % image.frame_count();
                *began = now;
            }
            window.request_animation_frame();
        }
        (state.frame, state.playing)
    });
    let picture = gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let fitted = ObjectFit::Contain.get_bounds(bounds, image.size(frame));
            let _ = window.paint_image(
                bounds,
                fitted,
                gpui::Corners::default(),
                image,
                frame,
                false,
            );
        },
    )
    .size_full()
    .into_any_element();
    let hint = if playing {
        tr(locale, "message-content.pauseAnimation", "Pausar animação")
    } else {
        tr(
            locale,
            "message-content.resumeAnimation",
            "Retomar animação",
        )
    };
    let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    };
    let button = div()
        .id("gif-thumbnail-toggle")
        .absolute()
        .bottom(px(0.))
        .right(px(0.))
        .size(px(28.))
        .rounded(px(6.))
        .bg(theme.color("gifPlaybackControlBackground"))
        .flex()
        .items_center()
        .justify_center()
        .tab_index(0)
        .cursor_pointer()
        .opacity(0.)
        .group_hover("gif-image-tile", |style| style.opacity(1.))
        .focus(|style| style.opacity(1.))
        .child(crate::ui::assets::fluent_icon(
            if playing {
                "PauseRegular"
            } else {
                "PlayFilled"
            },
            tone,
            16.,
        ))
        .tooltip(move |_, cx| {
            cx.new(|_| crate::ui::shared::StyledToolTip::new(theme, hint.clone()))
                .into()
        })
        .on_click(move |_, _, cx| {
            playback.update(cx, |state, cx| {
                state.playing = !state.playing;
                state.last_frame = None;
                cx.notify();
            });
            cx.stop_propagation();
        })
        .into_any_element();
    let button = if show_playback_control {
        button
    } else {
        div().into_any_element()
    };
    (picture, button)
}

pub(super) fn tile_size(
    width: u32,
    height: u32,
    max_width: f32,
    max_height: f32,
    fallback_width: f32,
    fallback_height: f32,
) -> (f32, f32) {
    if width == 0 || height == 0 {
        return (fallback_width, fallback_height);
    }
    let width = width as f32;
    let height = height as f32;
    let scale = 1.0_f32.min(max_width / width).min(max_height / height);
    (
        (width * scale).round().max(1.),
        (height * scale).round().max(1.),
    )
}

pub(super) fn image_source(raw: &str) -> ImageSource {
    if let Ok(url) = url::Url::parse(raw)
        && url.scheme() == "file"
        && let Ok(path) = url.to_file_path()
    {
        return ImageSource::from(path);
    }
    if PathBuf::from(raw).is_absolute() {
        ImageSource::from(PathBuf::from(raw))
    } else {
        ImageSource::from(raw.to_owned())
    }
}

fn image_resource(raw: &str) -> Option<gpui::Resource> {
    match image_source(raw) {
        ImageSource::Resource(resource) => Some(resource),
        _ => None,
    }
}
