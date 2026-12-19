use gpui::{
    AnyElement, Decorations, SharedString, TitlebarOptions, Window, WindowDecorations,
    WindowOptions, prelude::*, px,
};

/// Radius used when the Linux app draws its own frame. Server-side
/// decorations are left to the desktop environment, which supplies its own
/// corner shape.
pub(crate) const CLIENT_WINDOW_CORNER_RADIUS_POINTS: f32 = 12.;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ClientWindowCornerMask {
    pub(crate) top_left: bool,
    pub(crate) top_right: bool,
    pub(crate) bottom_right: bool,
    pub(crate) bottom_left: bool,
}

impl ClientWindowCornerMask {
    pub(crate) fn any(self) -> bool {
        self.top_left || self.top_right || self.bottom_right || self.bottom_left
    }
}

pub(crate) fn client_window_corner_mask(window: &Window) -> ClientWindowCornerMask {
    #[cfg(target_os = "linux")]
    {
        let gpui::Decorations::Client { tiling } = window.window_decorations() else {
            return ClientWindowCornerMask::default();
        };
        let frame_available = !window.is_maximized() && !window.is_fullscreen();
        return ClientWindowCornerMask {
            top_left: frame_available && !tiling.top && !tiling.left,
            top_right: frame_available && !tiling.top && !tiling.right,
            bottom_right: frame_available && !tiling.bottom && !tiling.right,
            bottom_left: frame_available && !tiling.bottom && !tiling.left,
        };
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        ClientWindowCornerMask::default()
    }
}

/// Keeps the blur region aligned with the rounded panels drawn by each Linux
/// window layout, without adding an app-drawn inset or shadow.
pub(crate) fn clip_client_window_corners(
    _window: &mut Window,
    content: impl IntoElement,
) -> AnyElement {
    #[cfg(target_os = "linux")]
    {
        let corners = client_window_corner_mask(_window);
        let radius = px(CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let zero = px(0.);
        let top_left = if corners.top_left { radius } else { zero };
        let top_right = if corners.top_right { radius } else { zero };
        let bottom_right = if corners.bottom_right { radius } else { zero };
        let bottom_left = if corners.bottom_left { radius } else { zero };
        _window.set_client_inset(px(0.));
        _window.set_client_corner_radii(gpui::Corners {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        });
    }

    content.into_any_element()
}

/// Logical point height shared by the prejoin and live-meeting titlebars.
pub const MEETING_TITLEBAR_HEIGHT_POINTS: f32 = 30.;
/// Backing-pixel measurements shared by both meeting titlebars.
pub const MEETING_TITLEBAR_CONTENT_GAP_PHYSICAL: f32 = 8.;
pub const MEETING_TITLEBAR_PROFILE_SIZE_PHYSICAL: f32 = 30.;
pub const MEETING_TITLEBAR_MORE_BUTTON_SIZE_PHYSICAL: f32 = 28.;
pub const MEETING_TITLEBAR_MORE_ICON_SIZE_PHYSICAL: f32 = 20.;
pub const MEETING_TITLEBAR_CONTENT_LEFT_INSET_MACOS_POINTS: f32 = 82.;

#[cfg(any(target_os = "macos", test))]
const MACOS_TRAFFIC_LIGHT_HEIGHT_POINTS: f32 = 14.;
#[cfg(target_os = "macos")]
const MACOS_TRAFFIC_LIGHT_LEFT_INSET_POINTS: f32 = 9.;

#[cfg(any(target_os = "macos", test))]
fn traffic_light_vertical_inset(titlebar_height_points: f32) -> f32 {
    ((titlebar_height_points - MACOS_TRAFFIC_LIGHT_HEIGHT_POINTS) / 2.).max(0.)
}

#[cfg(target_os = "macos")]
pub fn position_meeting_titlebar_traffic_lights(window: &gpui::Window) {
    position_titlebar_traffic_lights_for_height(window, MEETING_TITLEBAR_HEIGHT_POINTS);
}

#[cfg(target_os = "macos")]
pub fn position_titlebar_traffic_lights_for_height(
    window: &gpui::Window,
    titlebar_height_points: f32,
) {
    let vertical_inset = traffic_light_vertical_inset(titlebar_height_points);

    // GPUI forwards this point to AppKit and sizes the native titlebar container
    // around the controls. Center them inside the measured custom titlebar row.
    window.set_traffic_light_position(gpui::point(
        gpui::px(MACOS_TRAFFIC_LIGHT_LEFT_INSET_POINTS),
        gpui::px(vertical_inset),
    ));
}

/// Platform family used to select the same chrome strategy as
/// `windowing/WindowChromePolicy.qml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowPlatform {
    MacOs,
    Windows,
    Linux,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowChromeMode {
    /// Keep the operating system caption and its native controls.
    NativeCaption,
    /// Draw the titlebar with the client area and provide resize handles.
    ClientSideFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowChromePolicy {
    pub platform: WindowPlatform,
    pub mode: WindowChromeMode,
    pub uses_native_caption: bool,
    pub uses_client_side_fallback: bool,
    pub needs_resize_handles: bool,
    pub window_title: &'static str,
}

impl WindowChromePolicy {
    pub const fn for_platform(platform: WindowPlatform) -> Self {
        let native_caption = matches!(platform, WindowPlatform::MacOs | WindowPlatform::Windows);
        Self {
            platform,
            mode: if native_caption {
                WindowChromeMode::NativeCaption
            } else {
                WindowChromeMode::ClientSideFallback
            },
            uses_native_caption: native_caption,
            uses_client_side_fallback: !native_caption,
            needs_resize_handles: !native_caption,
            window_title: "",
        }
    }

    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::for_platform(WindowPlatform::MacOs)
        }
        #[cfg(target_os = "windows")]
        {
            Self::for_platform(WindowPlatform::Windows)
        }
        #[cfg(target_os = "linux")]
        {
            Self::for_platform(WindowPlatform::Linux)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            Self::for_platform(WindowPlatform::Other)
        }
    }

    /// Whether the shell should use its compact custom-titlebar layout.
    /// Linux follows the effective decorations on the main window; Windows
    /// and macOS always use the app's titlebar layout.
    pub fn custom_titlebar_visible(self, window: &Window) -> bool {
        match self.platform {
            WindowPlatform::MacOs | WindowPlatform::Windows => true,
            WindowPlatform::Linux => {
                matches!(window.window_decorations(), Decorations::Client { .. })
            }
            WindowPlatform::Other => self.uses_client_side_fallback,
        }
    }

    /// Whether the app must draw minimize, size, and close controls. macOS
    /// keeps its native traffic lights inside the custom titlebar surface.
    pub fn uses_client_titlebar_controls(self, window: &Window) -> bool {
        match self.platform {
            WindowPlatform::Windows => true,
            WindowPlatform::Linux => self.custom_titlebar_visible(window),
            WindowPlatform::MacOs => false,
            WindowPlatform::Other => self.uses_client_side_fallback,
        }
    }

    pub fn app_titlebar_height(self, window: &Window) -> gpui::Pixels {
        px(if self.custom_titlebar_visible(window) {
            40.
        } else {
            44.
        })
    }

    pub fn app_rail_width(self, window: &Window) -> gpui::Pixels {
        let compact = self.custom_titlebar_visible(window);
        let narrow_window = window.bounds().size.width < px(900.);
        px(match (compact, narrow_window) {
            (true, true) => 52.,
            (true, false) => 60.,
            (false, true) => 56.,
            (false, false) => 66.,
        })
    }

    pub const fn app_owns_titlebar_drag(self) -> bool {
        matches!(self.platform, WindowPlatform::MacOs)
    }

    /// Configure the platform's default caption policy. Secondary windows use
    /// this path unless their own view explicitly replaces native chrome.
    pub fn configure_window_options(self, options: &mut WindowOptions) {
        options.is_resizable = true;
        options.titlebar = Some(TitlebarOptions {
            title: Some(SharedString::from(self.window_title)),
            appears_transparent: matches!(self.platform, WindowPlatform::MacOs),
            traffic_light_position: None,
        });
        // Preserve native decorations for Windows and macOS secondary windows.
        options.window_decorations =
            if matches!(self.platform, WindowPlatform::Linux | WindowPlatform::Other) {
                Some(WindowDecorations::Client)
            } else {
                None
            };
    }

    /// Main-window chrome can differ from secondary windows, which continue
    /// to use native captions unless their own view explicitly replaces them.
    pub fn configure_main_window_options(self, options: &mut WindowOptions) {
        self.configure_window_options(options);
        if matches!(self.platform, WindowPlatform::Windows)
            && let Some(titlebar) = options.titlebar.as_mut()
        {
            // GPUI's transparent titlebar mode hides the Windows caption so
            // AppTopBar can own its controls while the native frame remains
            // responsible for resizing and maximization.
            titlebar.appears_transparent = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MEETING_TITLEBAR_HEIGHT_POINTS, traffic_light_vertical_inset};

    #[test]
    fn traffic_lights_are_centered_in_the_meeting_titlebar() {
        assert_eq!(
            traffic_light_vertical_inset(MEETING_TITLEBAR_HEIGHT_POINTS),
            8.
        );
    }

    #[test]
    fn traffic_light_inset_never_exceeds_a_short_titlebar() {
        assert_eq!(traffic_light_vertical_inset(12.), 0.);
    }
}
