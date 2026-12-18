use gpui::{
    Context, CursorStyle, Div, MouseButton, Render, ResizeEdge, Window, div, prelude::*, px,
};

/// Invisible GPUI hit targets matching the eight resize regions from
/// `WindowResizeHandles.qml`. Mount as the last child of the window root.
pub struct WindowResizeHandlesView {
    pub active: bool,
    pub fullscreen: bool,
    pub inset: f32,
}

impl WindowResizeHandlesView {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            fullscreen: false,
            inset: if cfg!(target_os = "linux") { 10.0 } else { 6.0 },
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.active = active;
        cx.notify();
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool, cx: &mut Context<Self>) {
        self.fullscreen = fullscreen;
        cx.notify();
    }

    fn handle(&self, edge: ResizeEdge, cursor: CursorStyle) -> Div {
        div()
            .absolute()
            .bg(crate::ui::theme::Theme::dark().color("transparent"))
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                window.start_window_resize(edge);
            })
    }

    pub(crate) fn element(&self, window: &Window) -> gpui::AnyElement {
        if !self.active
            || self.fullscreen
            || window.is_fullscreen()
            || window.is_maximized()
            || !super::uses_client_titlebar(window)
        {
            return div().into_any_element();
        }

        let inset = px(self.inset);
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .child(
                self.handle(ResizeEdge::TopLeft, CursorStyle::ResizeUpLeftDownRight)
                    .top_0()
                    .left_0()
                    .w(inset)
                    .h(inset),
            )
            .child(
                self.handle(ResizeEdge::TopRight, CursorStyle::ResizeUpRightDownLeft)
                    .top_0()
                    .right_0()
                    .w(inset)
                    .h(inset),
            )
            .child(
                self.handle(ResizeEdge::BottomLeft, CursorStyle::ResizeUpRightDownLeft)
                    .bottom_0()
                    .left_0()
                    .w(inset)
                    .h(inset),
            )
            .child(
                self.handle(ResizeEdge::BottomRight, CursorStyle::ResizeUpLeftDownRight)
                    .bottom_0()
                    .right_0()
                    .w(inset)
                    .h(inset),
            )
            .child(
                self.handle(ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                    .left_0()
                    .top(inset)
                    .bottom(inset)
                    .w(inset),
            )
            .child(
                self.handle(ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                    .right_0()
                    .top(inset)
                    .bottom(inset)
                    .w(inset),
            )
            .child(
                self.handle(ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(inset)
                    .right(inset)
                    .h(inset),
            )
            .child(
                self.handle(ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                    .bottom_0()
                    .left(inset)
                    .right(inset)
                    .h(inset),
            )
            .into_any_element()
    }
}

impl Render for WindowResizeHandlesView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.windowing.window_resize_handles.WindowResizeHandlesView",
        );
        self.element(window)
    }
}
