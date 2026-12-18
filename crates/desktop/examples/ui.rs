//! Small shim that includes the exact app UI modules needed for the preview.

#[path = "../src/domain/presence.rs"]
pub mod presence_domain;

#[path = "../src/ui/assets.rs"]
pub mod assets;
#[path = "../src/ui/chat/presence_badge.rs"]
pub mod presence_badge;
#[path = "../src/ui/render_quality_preview.rs"]
pub mod render_quality_preview;
#[path = "../src/ui/theme.rs"]
pub mod theme;

pub mod chat {
    pub(super) use super::presence_badge::badge as avatar_presence_badge;
}

pub mod windowing {
    pub struct WindowChromePolicy {
        pub window_title: &'static str,
    }

    impl WindowChromePolicy {
        pub fn current() -> Self {
            Self { window_title: "" }
        }

        pub fn configure_window_options(&mut self, _options: &mut gpui::WindowOptions) {}
    }
}
