use crate::ui::theme::Theme;
use gpui::{div, prelude::*, px, rgb};

pub struct ChatSectionAction {
    pub label: String,
    pub glyph: String,
    pub enabled: bool,
}
impl ChatSectionAction {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.chat_section_action.render_fn_1");
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(5.))
            .text_size(px(11.))
            .text_color(rgb(if self.enabled {
                theme.text
            } else {
                theme.muted2
            }))
            .when(self.enabled, |el| el.cursor_pointer())
            .child(self.glyph.clone())
            .child(self.label.clone())
    }
}
