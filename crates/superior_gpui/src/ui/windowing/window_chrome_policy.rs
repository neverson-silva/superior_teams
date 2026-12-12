use gpui::{SharedString, TitlebarOptions, WindowDecorations, WindowOptions};

/// Logical point height shared by the prejoin and live-meeting titlebars.
pub const MEETING_TITLEBAR_HEIGHT_POINTS: f32 = 30.;

const MACOS_TRAFFIC_LIGHT_HEIGHT_POINTS: f32 = 14.;
const MACOS_TRAFFIC_LIGHT_LEFT_INSET_POINTS: f32 = 9.;

fn traffic_light_vertical_inset(titlebar_height_points: f32) -> f32 {
    ((titlebar_height_points - MACOS_TRAFFIC_LIGHT_HEIGHT_POINTS) / 2.).max(0.)
}

#[cfg(target_os = "macos")]
pub fn position_meeting_titlebar_traffic_lights(window: &gpui::Window) {
    let vertical_inset = traffic_light_vertical_inset(MEETING_TITLEBAR_HEIGHT_POINTS);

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

    /// Apply the closest public GPUI window settings to the Qt chrome policy.
    pub fn configure_window_options(self, options: &mut WindowOptions) {
        options.is_resizable = true;
        // On Windows, GPUI 0.3.0 has no ExpandedClientAreaHint equivalent.
        // `appears_transparent` hides the system titlebar instead of extending
        // the client area beneath retained caption controls, so keep it false.
        // is_resizable still enables GPUI's WS_THICKFRAME/WS_MAXIMIZEBOX path;
        // swap this branch when GPUI exposes an expanded client area with the
        // native caption buttons and Snap layout retained.
        options.titlebar = Some(TitlebarOptions {
            title: Some(SharedString::from(self.window_title)),
            appears_transparent: matches!(self.platform, WindowPlatform::MacOs),
            traffic_light_position: None,
        });
        options.window_decorations =
            if matches!(self.platform, WindowPlatform::Linux | WindowPlatform::Other) {
                Some(WindowDecorations::Client)
            } else {
                None
            };
    }
}

#[cfg(test)]
mod tests {
    use super::traffic_light_vertical_inset;

    #[test]
    fn traffic_lights_are_centered_in_the_meeting_titlebar() {
        assert_eq!(traffic_light_vertical_inset(MEETING_TITLEBAR_HEIGHT_POINTS), 8.);
    }

    #[test]
    fn traffic_light_inset_never_exceeds_a_short_titlebar() {
        assert_eq!(traffic_light_vertical_inset(12.), 0.);
    }
}
