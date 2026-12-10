use gpui::{SharedString, TitlebarOptions, WindowDecorations, WindowOptions};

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
