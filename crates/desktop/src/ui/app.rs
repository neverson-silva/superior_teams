mod root;
mod runner;

#[cfg(debug_assertions)]
pub(crate) use root::run_meeting_feedback_preview;
pub use root::{AppRoot, open_app_window};
pub use root::{FocusConversationSearch, FocusGlobalSearch};
pub(crate) use root::{
    media_video_preview_to_render_image, meeting_video_to_render_image,
    video_preview_to_render_image,
};

pub use runner::SuperiorTeamsApp;
