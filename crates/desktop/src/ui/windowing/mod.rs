mod application_modal;
#[cfg(target_os = "linux")]
pub(crate) mod background_blur;
#[cfg(target_os = "linux")]
mod linux_window_frame;
mod native_window;
pub(crate) mod notification_placement;
mod window_chrome_policy;
mod window_controls;
mod window_resize_handles;
mod window_role;

pub use application_modal::application_modal_input_shield;
#[cfg(target_os = "linux")]
pub(crate) use linux_window_frame::LinuxWindowFrame;
pub(crate) use native_window::is_builtin_display;
pub(crate) use window_chrome_policy::{
    CLIENT_WINDOW_CORNER_RADIUS_POINTS, client_window_corner_mask, clip_client_window_corners,
};
pub use window_chrome_policy::{
    MEETING_TITLEBAR_CONTENT_GAP_PHYSICAL, MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS,
    MEETING_TITLEBAR_HEIGHT_POINTS, MEETING_TITLEBAR_MORE_BUTTON_SIZE_PHYSICAL,
    MEETING_TITLEBAR_MORE_ICON_SIZE_PHYSICAL, MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL,
    WindowChromeMode, WindowChromePolicy, WindowPlatform,
};
#[cfg(target_os = "macos")]
pub(crate) use window_chrome_policy::{
    position_meeting_titlebar_traffic_lights, position_titlebar_traffic_lights_for_height,
};
pub(crate) use window_controls::{
    WindowControlIcon, app_rail_width, app_titlebar_height, client_window_controls,
    uses_client_titlebar, uses_custom_titlebar_layout, uses_rounded_application_shell,
    window_control_icon, window_control_surface,
};
pub use window_resize_handles::WindowResizeHandlesView;
pub use window_role::{ApplicationIntentKind, WindowModality, WindowRelationship, WindowRole};

pub(crate) mod incoming_call_surface;
