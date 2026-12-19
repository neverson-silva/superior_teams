//! Native notification surface policy, independent of a main application window.
use gpui::{Bounds, Pixels, Window, WindowBackgroundAppearance, point, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IncomingBackdrop {
    Solid,
    Blur,
    LiquidGlass,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct IncomingSurface {
    pub backdrop: IncomingBackdrop,
    pub reduce_motion: bool,
    pub bounds: Bounds<Pixels>,
    #[cfg(target_os = "macos")]
    native_origin: (f64, f64),
}

impl IncomingSurface {
    pub fn configure(window: &mut Window, glass: bool, solid: bool) -> Self {
        let mut surface = Self {
            backdrop: IncomingBackdrop::Solid,
            reduce_motion: false,
            bounds: window.bounds(),
            #[cfg(target_os = "macos")]
            native_origin: (0., 0.),
        };
        #[cfg(target_os = "macos")]
        if let Err(error) = macos::configure(window, glass, solid, &mut surface) {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
            eprintln!("[incoming-call] native material unavailable: {error}");
        }
        #[cfg(target_os = "windows")]
        windows::configure(window, solid, &mut surface);
        #[cfg(target_os = "linux")]
        linux::configure(window, solid, &mut surface);
        surface
    }

    /// Animation runs only while entering/exiting. AppKit moves and fades the
    /// complete material and content together; other backends animate content.
    pub fn animate(&self, window: &Window, progress: f32, exiting: bool) {
        #[cfg(target_os = "macos")]
        macos::animate(
            window,
            self.native_origin,
            progress,
            exiting,
            self.reduce_motion,
        );
        #[cfg(not(target_os = "macos"))]
        let _ = (window, progress, exiting);
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use objc2::{
        MainThreadMarker, msg_send,
        runtime::{AnyClass, AnyObject, Bool},
    };
    use objc2_app_kit::{
        NSAppearance, NSAppearanceNameVibrantDark, NSPopUpMenuWindowLevel, NSView, NSWindow,
        NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSProcessInfo};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    fn native(window: &Window) -> Result<objc2::rc::Retained<NSWindow>, String> {
        let handle = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return Err("AppKit handle missing".into());
        };
        // SAFETY: called only on the UI thread while GPUI owns this live view.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        view.window()
            .ok_or_else(|| "AppKit surface unavailable".into())
    }

    pub(super) fn configure(
        window: &mut Window,
        glass: bool,
        solid: bool,
        surface: &mut IncomingSurface,
    ) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or("AppKit main thread required")?;
        let native = native(window)?;
        // PopUp is an NSPanel, not a titled document window. Never attach it to
        // Main: an owner would hide it when Main is minimized.
        native.setStyleMask(NSWindowStyleMask::NonactivatingPanel);
        native.setLevel(NSPopUpMenuWindowLevel);
        native.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        native.setAnimationBehavior(NSWindowAnimationBehavior::None);
        native.setHasShadow(true);
        native.setMovable(false);
        native.setHidesOnDeactivate(false);
        native.setCanHide(false);
        let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
        surface.reduce_motion =
            unsafe { msg_send![&*workspace, accessibilityDisplayShouldReduceMotion] };
        let reduced_transparency: bool =
            unsafe { msg_send![&*workspace, accessibilityDisplayShouldReduceTransparency] };
        let increased_contrast: bool =
            unsafe { msg_send![&*workspace, accessibilityDisplayShouldIncreaseContrast] };
        let reduced_transparency = reduced_transparency || increased_contrast;
        if let Some(appearance) =
            NSAppearance::appearanceNamed(unsafe { NSAppearanceNameVibrantDark })
        {
            unsafe {
                let _: () = msg_send![&*native, setAppearance: &*appearance];
            }
        }
        if !solid && !reduced_transparency {
            window.set_background_appearance(WindowBackgroundAppearance::Blurred);
            surface.backdrop = IncomingBackdrop::Blur;
            let major = NSProcessInfo::processInfo()
                .operatingSystemVersion()
                .majorVersion;
            // Keep the optional API behind both OS and runtime class checks.
            if glass && major >= 27 {
                if let Some(class) = AnyClass::get(c"NSGlassEffectView") {
                    window.set_background_appearance(WindowBackgroundAppearance::Transparent);
                    if let Some(content) = native.contentView() {
                        unsafe {
                            let allocated: *mut AnyObject = msg_send![class, alloc];
                            let effect: *mut AnyObject =
                                msg_send![allocated, initWithFrame: content.frame()];
                            if !effect.is_null() {
                                let _: () = msg_send![effect, setCornerRadius: 20.0_f64];
                                let _: () = msg_send![effect, setContentView: &*content];
                                native.setContentView(Some(&*(effect as *const NSView)));
                                let _: () = msg_send![effect, release];
                                surface.backdrop = IncomingBackdrop::LiquidGlass;
                            } else {
                                window
                                    .set_background_appearance(WindowBackgroundAppearance::Blurred);
                            }
                        }
                    }
                }
            }
        } else {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        }
        if let Some(content) = native.contentView() {
            content.setWantsLayer(true);
            unsafe {
                let layer: *mut AnyObject = msg_send![&*content, layer];
                if !layer.is_null() {
                    let _: () = msg_send![layer, setCornerRadius: 20.0_f64];
                    let _: () = msg_send![layer, setMasksToBounds: Bool::YES];
                }
            }
        }
        // Initial presentation doesn't activate NSApplication or make a key window.
        let origin = native.frame().origin;
        surface.native_origin = (origin.x, origin.y);
        native.setAlphaValue(if surface.reduce_motion { 1.0 } else { 0.0 });
        native.orderFrontRegardless();
        let _ = mtm;
        Ok(())
    }

    pub(super) fn animate(
        window: &Window,
        origin: (f64, f64),
        progress: f32,
        exiting: bool,
        reduce_motion: bool,
    ) {
        let Ok(native) = native(window) else { return };
        let alpha = if exiting { 1. - progress } else { progress };
        native.setAlphaValue(f64::from(alpha.clamp(0., 1.)));
        let offset = if reduce_motion {
            0.
        } else {
            f64::from(1. - alpha) * -14.
        };
        native.setFrameOrigin(NSPoint::new(origin.0, origin.1 + offset));
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            attribute: u32,
            value: *const core::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    pub(super) fn configure(window: &mut Window, solid: bool, surface: &mut IncomingSurface) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as HWND;
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (style | WS_EX_TOOLWINDOW as isize | WS_EX_NOACTIVATE as isize)
                    & !(WS_EX_APPWINDOW as isize),
            );
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let rounded = 2_i32; // DWMWCP_ROUND
            DwmSetWindowAttribute(hwnd, 33, (&rounded as *const i32).cast(), 4);
            // SPI_GETHIGHCONTRAST is handled by the requested solid appearance.
            let mut animation = ANIMATIONINFO {
                cbSize: core::mem::size_of::<ANIMATIONINFO>() as u32,
                iMinAnimate: 1,
            };
            SystemParametersInfoW(
                SPI_GETANIMATION,
                animation.cbSize,
                (&mut animation as *mut ANIMATIONINFO).cast(),
                0,
            );
            surface.reduce_motion = animation.iMinAnimate == 0;
            if !solid {
                let material = 3_i32; // DWMSBT_TRANSIENTWINDOW, Windows 11 22621+
                if DwmSetWindowAttribute(hwnd, 38, (&material as *const i32).cast(), 4) >= 0 {
                    surface.backdrop = IncomingBackdrop::Blur;
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    pub(super) fn configure(window: &mut Window, solid: bool, surface: &mut IncomingSurface) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        match handle.as_raw() {
            RawWindowHandle::Wayland(_) => {
                // Layer-shell placement is negotiated by WindowOptions; never
                // assign an xdg role or a foreign event queue to GPUI's surface.
                if !solid {
                    // Blur capabilities are prepared off the UI thread by the
                    // presentation coordinator; unknown stays solid.
                    let _ = surface;
                }
            }
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => {
                // GPUI PopUp uses override-redirect on X11. The coordinator uses
                // Floating instead and applies EWMH notification/above hints.
                let _ = super::super::native_window::set_topmost(window, true);
            }
            _ => {}
        }
    }
}

pub(crate) fn notification_options(
    cx: &mut gpui::App,
    preferred: Option<gpui::DisplayId>,
) -> Option<gpui::WindowOptions> {
    use gpui::{WindowBounds, WindowOptions, size};
    let position = super::notification_placement::system_notification_position();
    let display = cx
        .displays()
        .into_iter()
        .find(|display| Some(display.id()) == preferred)
        .or_else(|| cx.primary_display())?;
    let display_id = Some(display.id());
    let visible = display.visible_bounds();
    let bounds = position.window_bounds(
        visible,
        size(
            px(crate::ui::meeting::incoming_call_notification::INCOMING_NOTIFICATION_WIDTH),
            px(crate::ui::meeting::incoming_call_notification::INCOMING_NOTIFICATION_HEIGHT),
        ),
        px(16.),
    );
    let mut options = WindowOptions {
        display_id,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        show: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    super::WindowRole::IncomingCall.configure_options(&mut options);
    #[cfg(target_os = "linux")]
    {
        options.show = true;
        options.window_decorations = Some(gpui::WindowDecorations::Client);
        if cx.compositor_name() == "Wayland" {
            use crate::ui::windowing::notification_placement::{
                NotificationHorizontal, NotificationVertical,
            };
            use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
            let mut anchor = Anchor::empty();
            match position.horizontal {
                NotificationHorizontal::Left => anchor |= Anchor::LEFT,
                NotificationHorizontal::Right => anchor |= Anchor::RIGHT,
                _ => {}
            }
            match position.vertical {
                NotificationVertical::Top => anchor |= Anchor::TOP,
                NotificationVertical::Bottom => anchor |= Anchor::BOTTOM,
            }
            let edge = px(16.);
            let zero = px(0.);
            options.kind = gpui::WindowKind::LayerShell(LayerShellOptions {
                namespace: "superior-teams-incoming-call".into(),
                layer: Layer::Top,
                anchor,
                margin: Some((
                    if anchor.contains(Anchor::TOP) {
                        edge
                    } else {
                        zero
                    },
                    if anchor.contains(Anchor::RIGHT) {
                        edge
                    } else {
                        zero
                    },
                    if anchor.contains(Anchor::BOTTOM) {
                        edge
                    } else {
                        zero
                    },
                    if anchor.contains(Anchor::LEFT) {
                        edge
                    } else {
                        zero
                    },
                )),
                keyboard_interactivity: KeyboardInteractivity::OnDemand,
                ..Default::default()
            });
        }
    }
    #[cfg(target_os = "windows")]
    {
        options.show = true;
    }
    Some(options)
}
