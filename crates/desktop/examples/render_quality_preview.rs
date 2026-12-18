//! Run with `cargo run --manifest-path crates/desktop/Cargo.toml --example render_quality_preview`.
//! This window renders the production icon and presence components without starting chat services.
#![allow(dead_code)]

mod ui;

fn main() {
    gpui_platform::application().run(|cx| {
        ui::render_quality_preview::open_render_quality_preview_window(cx);
    });
}
