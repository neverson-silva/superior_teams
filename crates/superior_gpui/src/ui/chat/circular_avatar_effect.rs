use gpui::{div, prelude::*, px, rgb};

/// GPUI group avatar compositor. The QT implementation uses a shader mask;
/// this native element arrangement keeps the same member mosaic and clipping.
pub struct CircularAvatarEffect {
    pub members: Vec<(String, u32)>,
}
impl CircularAvatarEffect {
    pub fn render(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_wrap()
            .size(px(40.))
            .rounded_full()
            .overflow_hidden()
            .children(self.members.iter().take(4).map(|(initials, tint)| {
                div()
                    .size(px(20.))
                    .bg(rgb(*tint))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.))
                    .text_color(rgb(0xffffff))
                    .child(initials.clone())
            }))
    }
}
