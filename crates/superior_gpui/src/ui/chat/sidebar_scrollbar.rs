use super::ChatView;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, MouseButton, MouseMoveEvent, Pixels,
    ScrollHandle, Window, WindowAppearance, div, point, prelude::*, px, rgb,
};
use std::time::Duration;

const WIDTH: f32 = 5.;
const PADDING: f32 = 2.;
const FADE_DELAY_MS: u64 = 450;
const FADE_MS: u64 = 200;
const ACTIVE_OPACITY: f32 = 0.75;

#[derive(Default)]
pub(super) struct SidebarScrollbar {
    hovered: bool,
    grab_offset: Option<Pixels>,
    activity: u64,
}

impl SidebarScrollbar {
    pub(super) fn activate(&mut self) {
        self.activity = self.activity.wrapping_add(1);
    }
}

struct Geometry {
    track_top: Pixels,
    travel: Pixels,
    thumb_top: Pixels,
    thumb_height: Pixels,
    max_offset: Pixels,
}

impl Geometry {
    fn from_scroll(handle: &ScrollHandle) -> Option<Self> {
        let bounds = handle.bounds();
        let height = bounds.size.height;
        let max_offset = handle.max_offset().y;
        if max_offset <= px(0.) || height <= px(PADDING * 2.) {
            return None;
        }
        let track_height = height - px(PADDING * 2.);
        let visible = height / (height + max_offset);
        // Qt Quick Controls Basic minimumSize = width/height for vertical bars.
        let thumb_height = track_height * visible.max(px(WIDTH) / height).min(1.);
        let travel = track_height - thumb_height;
        let fraction = (-handle.offset().y / max_offset).clamp(0., 1.);
        Some(Self {
            track_top: bounds.origin.y + px(PADDING),
            travel,
            thumb_top: px(PADDING) + travel * fraction,
            thumb_height,
            max_offset,
        })
    }

    fn drag(&self, handle: &ScrollHandle, pointer_y: Pixels, grab_offset: Pixels) {
        if self.travel > px(0.) {
            let fraction = ((pointer_y - self.track_top - grab_offset) / self.travel).clamp(0., 1.);
            handle.set_offset(point(handle.offset().x, -self.max_offset * fraction));
        }
    }
}

impl ChatView {
    fn finish_sidebar_scroll_drag(&mut self, event: &gpui::MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(grab) = self.chat_list_scrollbar.grab_offset.take() {
            if let Some(geometry) = Geometry::from_scroll(&self.chat_list_scroll_handle) {
                let bounds = self.chat_list_scroll_handle.bounds();
                if event.position.y >= geometry.track_top
                    && event.position.y < bounds.bottom() - px(PADDING)
                {
                    geometry.drag(&self.chat_list_scroll_handle, event.position.y, grab);
                    self.load_chat_list_at_end();
                }
            }
            self.chat_list_scrollbar.activate();
            cx.notify();
        }
    }

    pub(super) fn drag_sidebar_scrollbar(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.dragging()
            && let Some(grab) = self.chat_list_scrollbar.grab_offset
            && let Some(geometry) = Geometry::from_scroll(&self.chat_list_scroll_handle)
        {
            geometry.drag(&self.chat_list_scroll_handle, event.position.y, grab);
            self.load_chat_list_at_end();
            cx.notify();
        }
    }

    pub(super) fn render_sidebar_scrollbar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let geometry = Geometry::from_scroll(&self.chat_list_scroll_handle)?;
        let pressed = self.chat_list_scrollbar.grab_offset.is_some();
        let active = pressed || self.chat_list_scrollbar.hovered;
        let activity = self.chat_list_scrollbar.activity;
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        // Qt 6.12 Cocoa QPalette probes for the Basic ScrollBar's Mid and Dark
        // roles. The palette follows the system appearance, not app theme.
        let color = match (dark, pressed) {
            (true, false) => 0x626262,
            (true, true) => 0xc8c9cb,
            (false, false) => 0xbdbdbd,
            (false, true) => 0x353637,
        };
        let thumb = div()
            .absolute()
            .left(px(PADDING))
            .top(geometry.thumb_top)
            .w(px(WIDTH - PADDING * 2.))
            .h(geometry.thumb_height)
            .rounded_full()
            .bg(rgb(color));
        let thumb = if active {
            Some(thumb.opacity(ACTIVE_OPACITY).into_any_element())
        } else if activity != 0 {
            Some(
                thumb
                    .with_animation(
                        ("chat-list-scrollbar-fade", activity),
                        Animation::new(Duration::from_millis(FADE_DELAY_MS + FADE_MS)),
                        |thumb, progress| {
                            let elapsed = progress * (FADE_DELAY_MS + FADE_MS) as f32;
                            let remaining =
                                ((FADE_DELAY_MS + FADE_MS) as f32 - elapsed) / FADE_MS as f32;
                            thumb.opacity(ACTIVE_OPACITY * remaining.clamp(0., 1.))
                        },
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        Some(
            div()
                .id("chat-list-scrollbar")
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px(WIDTH))
                .children(thumb)
                .on_hover(cx.listener(|this, hovered, _, cx| {
                    this.chat_list_scrollbar.hovered = *hovered;
                    if !*hovered {
                        this.chat_list_scrollbar.activate();
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                        if let Some(geometry) = Geometry::from_scroll(&this.chat_list_scroll_handle)
                        {
                            let bounds = this.chat_list_scroll_handle.bounds();
                            let offset = event.position.y - bounds.origin.y - geometry.thumb_top;
                            this.chat_list_scrollbar.grab_offset =
                                Some(if offset >= px(0.) && offset <= geometry.thumb_height {
                                    offset
                                } else {
                                    geometry.thumb_height / 2.
                                });
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, event, _, cx| this.finish_sidebar_scroll_drag(event, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, event, _, cx| this.finish_sidebar_scroll_drag(event, cx)),
                )
                .into_any_element(),
        )
    }
}
