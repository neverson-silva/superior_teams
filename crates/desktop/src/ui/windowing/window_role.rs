use gpui::{AnyWindowHandle, App, Window, WindowKind, WindowOptions};

use super::{
    native_window,
    window_chrome_policy::{WindowChromePolicy, WindowPlatform},
};

/// Product-level window intent, kept independent of GPUI's current window API.
///
/// GPUI 0.3.0 has `WindowKind::Dialog`, but no explicit owner or always-on-top
/// option, and its dialog behavior is not a cross-platform app-modal policy.
/// Keep product intent separate and apply the supported parts natively.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowRole {
    Main,
    Authentication,
    MeetingPrejoin,
    LiveMeeting,
    MeetingToast,
    MeetingFeedback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowModality {
    Modeless,
    ApplicationModal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowRelationship {
    pub transient_owner: Option<WindowRole>,
    pub modality: WindowModality,
    pub topmost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplicationIntentKind {
    Authentication,
    MeetingPrejoin,
    MeetingFeedback,
    Other,
}

impl WindowRole {
    pub const fn relationship(self) -> WindowRelationship {
        match self {
            Self::Main => WindowRelationship {
                transient_owner: None,
                modality: WindowModality::Modeless,
                topmost: false,
            },
            Self::Authentication => WindowRelationship {
                transient_owner: None,
                modality: WindowModality::ApplicationModal,
                topmost: false,
            },
            // A macOS preview is an independent window. Minimizing it must
            // leave the main window usable and let the user restore it there.
            Self::MeetingPrejoin if cfg!(target_os = "macos") => WindowRelationship {
                transient_owner: None,
                modality: WindowModality::Modeless,
                topmost: false,
            },
            Self::MeetingPrejoin => WindowRelationship {
                transient_owner: Some(Self::Main),
                modality: WindowModality::ApplicationModal,
                topmost: false,
            },
            // The meeting is a first-class macOS window, like Teams' call
            // window. Attaching it as a child of Main makes it behave like an
            // overlay and prevents normal window cycling/full-screen behavior.
            Self::LiveMeeting if cfg!(target_os = "macos") => WindowRelationship {
                transient_owner: None,
                modality: WindowModality::Modeless,
                topmost: false,
            },
            Self::LiveMeeting => WindowRelationship {
                transient_owner: Some(Self::Main),
                modality: WindowModality::Modeless,
                topmost: false,
            },
            Self::MeetingToast => WindowRelationship {
                transient_owner: None,
                modality: WindowModality::Modeless,
                topmost: true,
            },
            Self::MeetingFeedback => WindowRelationship {
                transient_owner: Some(Self::Main),
                modality: WindowModality::ApplicationModal,
                topmost: false,
            },
        }
    }

    pub const fn gpui_kind(self) -> WindowKind {
        self.gpui_kind_for_platform(WindowChromePolicy::current().platform)
    }

    /// Select the closest GPUI window kind for a platform.
    pub const fn gpui_kind_for_platform(self, platform: WindowPlatform) -> WindowKind {
        match (self, platform) {
            // Use a regular NSWindow so macOS exposes it in the window
            // switcher and provides the standard zoom/full-screen control.
            (Self::LiveMeeting, WindowPlatform::MacOs) => WindowKind::Normal,
            (Self::MeetingToast, _) => WindowKind::PopUp,
            (Self::MeetingFeedback, _) => WindowKind::Normal,
            // GPUI 0.3.0 creates an NSPanel for Floating, which its macOS window
            // enumeration does not report as a main window. Keep these windows
            // listable; native_window still applies their topmost and modal policy.
            (Self::Authentication | Self::MeetingPrejoin, WindowPlatform::MacOs) => {
                WindowKind::Normal
            }
            (Self::Main, _) => WindowKind::Normal,
            (Self::Authentication | Self::MeetingPrejoin | Self::LiveMeeting, _) => {
                WindowKind::Floating
            }
        }
    }

    /// Apply the closest public GPUI 0.3.0 window kind for this product role.
    ///
    /// Wayland `Floating` still uses GPUI's focused-window parent, since the
    /// raw handle exposes a wl_surface and GPUI owns the xdg_toplevel role.
    pub fn configure_options(self, options: &mut WindowOptions) {
        #[cfg(target_os = "linux")]
        {
            options.app_id =
                Some(crate::infrastructure::local::desktop_notifications::DESKTOP_APP_ID.into());
        }
        options.kind = self.gpui_kind();
    }

    /// Apply platform hints after GPUI has created the native window. Keep the
    /// GPUI kind as the fallback when an owner or a platform API is unavailable.
    pub fn configure_native(
        self,
        window: &mut Window,
        owner: Option<AnyWindowHandle>,
        cx: &mut App,
    ) {
        // The caller may be inside an update of the owner window. Defer until
        // GPUI returns both windows to the app so their handles are borrowable.
        window.defer(cx, move |window, cx| {
            let relationship = self.relationship();
            let apply = |owner: Option<&Window>| {
                native_window::apply(
                    window,
                    owner,
                    relationship.topmost,
                    relationship.modality == WindowModality::ApplicationModal,
                )
            };
            let result =
                if let Some(owner) = owner.filter(|_| relationship.transient_owner.is_some()) {
                    owner
                        .update(cx, |_, owner, _| apply(Some(owner)))
                        .unwrap_or_else(|_| apply(None))
                } else {
                    apply(None)
                };
            if let Err(error) = result {
                eprintln!("Could not apply native settings for {self:?}: {error}");
            }
            if relationship.modality == WindowModality::ApplicationModal {
                #[cfg(target_os = "macos")]
                if let Err(error) = native_window::begin_modal(window) {
                    eprintln!(
                        "Could not register AppKit modal input filtering for {self:?}: {error}"
                    );
                }
                let modal_handle = window.window_handle();
                for target_handle in cx.windows() {
                    if target_handle == modal_handle {
                        continue;
                    }
                    match target_handle.update(cx, |_, target, _| {
                        native_window::block_for_modal(window, target)
                    }) {
                        Ok(Err(error)) => {
                            eprintln!("Could not block a window for {self:?}: {error}");
                        }
                        Err(error) => {
                            eprintln!("Could not access a window for {self:?}: {error}");
                        }
                        Ok(Ok(())) => {}
                    }
                }
            }
        });
    }

    /// Reapply the existing owner and modality policy while changing the
    /// native topmost hint for a window menu action.
    pub fn set_topmost(self, window: &mut Window, topmost: bool, cx: &mut App) {
        window.defer(cx, move |window, _cx| {
            if let Err(error) = native_window::set_topmost(window, topmost) {
                eprintln!("Could not update topmost state for {self:?}: {error}");
            }
        });
    }

    /// Use native hide/show only when the backend exposes a stable window
    /// operation; Wayland falls back to GPUI's remove/reopen lifecycle.
    pub fn set_native_visible(window: &Window, visible: bool) -> Result<bool, String> {
        native_window::set_visible(window, visible)
    }

    /// Restore native modal targets and detach a transient relationship before
    /// GPUI destroys the native window.
    pub fn release_native_window(window: &Window) {
        if let Err(error) = native_window::release_modal(window) {
            eprintln!("Could not release native modal state: {error}");
        }
        if let Err(error) = native_window::detach_owner(window) {
            eprintln!("Could not detach native window owner: {error}");
        }
    }

    /// Clear a stale platform modal filter after the last application-modal
    /// window has closed. GPUI 0.3.0 does not expose native AppKit modality.
    pub fn clear_native_modal_state() {
        if let Err(error) = native_window::clear_modal_state() {
            eprintln!("Could not clear native modal state: {error}");
        }
    }

    pub const fn allows_application_intent(self, intent: ApplicationIntentKind) -> bool {
        match (self, intent) {
            (Self::Authentication, ApplicationIntentKind::Authentication) => true,
            (Self::MeetingPrejoin, ApplicationIntentKind::MeetingPrejoin) => true,
            (Self::Main | Self::LiveMeeting, _) => true,
            (Self::MeetingFeedback, ApplicationIntentKind::MeetingFeedback) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WindowModality, WindowRole};
    use crate::ui::windowing::window_chrome_policy::WindowPlatform;
    use gpui::WindowKind;

    #[test]
    fn live_meeting_is_a_regular_independent_macos_window() {
        assert_eq!(
            WindowRole::LiveMeeting.gpui_kind_for_platform(WindowPlatform::MacOs),
            WindowKind::Normal
        );

        if cfg!(target_os = "macos") {
            let relationship = WindowRole::LiveMeeting.relationship();
            assert_eq!(relationship.transient_owner, None);
            assert_eq!(relationship.modality, WindowModality::Modeless);
        }
    }

    #[test]
    fn live_meeting_keeps_platform_specific_floating_kind_elsewhere() {
        assert_eq!(
            WindowRole::LiveMeeting.gpui_kind_for_platform(WindowPlatform::Linux),
            WindowKind::Floating
        );
        assert_eq!(
            WindowRole::LiveMeeting.gpui_kind_for_platform(WindowPlatform::Windows),
            WindowKind::Floating
        );
    }
}
