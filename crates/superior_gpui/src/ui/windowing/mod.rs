mod application_modal;
mod native_window;
mod window_chrome_policy;
mod window_resize_handles;
mod window_role;

pub use application_modal::application_modal_input_shield;
pub(crate) use native_window::is_builtin_display;
#[cfg(target_os = "macos")]
pub(crate) use window_chrome_policy::position_live_meeting_traffic_lights;
pub use window_chrome_policy::{
    LIVE_MEETING_TITLEBAR_HEIGHT_PHYSICAL, WindowChromeMode, WindowChromePolicy, WindowPlatform,
};
pub use window_resize_handles::WindowResizeHandlesView;
pub use window_role::{ApplicationIntentKind, WindowModality, WindowRelationship, WindowRole};
