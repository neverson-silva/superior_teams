use crate::ui::theme::Theme;
use gpui::{div, prelude::*, px, rgb};

/// GPUI group avatar compositor. The QT implementation uses a shader mask;
/// this native element arrangement keeps the same member mosaic and clipping.
pub struct CircularAvatarEffect {
    pub members: Vec<(String, u32)>,
}
impl CircularAvatarEffect {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.circular_avatar_effect.render_fn_1");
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
                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                    .child(initials.clone())
            }))
    }
}
