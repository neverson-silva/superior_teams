use gpui::{div, prelude::*, px, rgb};

/// Fluent System Icons are represented with native glyphs until font asset
/// loading is wired by the GPUI shell.
pub struct FluentGlyph {
    pub glyph: String,
    pub color: u32,
    pub size: f32,
}
impl FluentGlyph {
    pub fn render(&self) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.fluent_glyph.render_fn_1");
        div()
            .text_size(px(self.size))
            .text_color(rgb(self.color))
            .child(self.glyph.clone())
    }
}
