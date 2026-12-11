//! Platform window behavior layered onto windows owned by GPUI 0.3.0.

use gpui::{DisplayId, Window};

/// Returns whether a GPUI display is an integrated panel when the platform
/// exposes that distinction. Unknown platforms deliberately return `None` so
/// callers can choose a conservative restored size.
#[cfg(target_os = "macos")]
pub(crate) fn is_builtin_display(display_id: Option<DisplayId>) -> Option<bool> {
    let display_id = display_id?;
    let display_id = u64::from(display_id) as u32;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGDisplayIsBuiltin(display: u32) -> u32;
    }

    // GPUI's macOS DisplayId is the CGDirectDisplayID obtained from NSScreen.
    Some(unsafe { CGDisplayIsBuiltin(display_id) != 0 })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn is_builtin_display(_: Option<DisplayId>) -> Option<bool> {
    None
}

#[cfg(target_os = "macos")]
pub(super) fn set_topmost(window: &Window, topmost: bool) -> Result<(), String> {
    use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    // SAFETY: GPUI returns its live NSView on AppKit's thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or("GPUI view has no AppKit window")?;
    native.setLevel(if topmost {
        NSFloatingWindowLevel
    } else {
        NSNormalWindowLevel
    });
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn set_topmost(window: &Window, topmost: bool) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        },
    };

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("expected a Win32 window handle".into());
    };
    // SAFETY: This GPUI HWND is live and the call is made on its UI thread.
    let success = unsafe {
        SetWindowPos(
            handle.hwnd.get() as HWND,
            if topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
    if success == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn set_topmost(window: &Window, topmost: bool) -> Result<(), String> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask},
        wrapper::ConnectionExt as _,
        xcb_ffi::XCBConnection,
    };

    let display = window.display_handle().map_err(|err| err.to_string())?;
    let RawDisplayHandle::Xcb(display) = display.as_raw() else {
        // GPUI 0.3.0 does not expose an xdg_toplevel handle on Wayland.
        return Ok(());
    };
    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::Xcb(handle) = handle.as_raw() else {
        return Err("expected an XCB window handle".into());
    };
    let Some(raw_connection) = display.connection else {
        return Err("GPUI did not provide its XCB connection".into());
    };
    // SAFETY: This wrapper only sends requests through GPUI's borrowed connection.
    let connection =
        unsafe { XCBConnection::from_raw_xcb_connection(raw_connection.as_ptr(), false) }
            .map_err(|err| err.to_string())?;
    let screen = connection
        .setup()
        .roots
        .get(display.screen as usize)
        .ok_or("invalid X11 screen")?;
    let above = connection
        .intern_atom(false, b"_NET_WM_STATE_ABOVE")
        .map_err(|err| err.to_string())?
        .reply()
        .map_err(|err| err.to_string())?
        .atom;
    let state = connection
        .intern_atom(false, b"_NET_WM_STATE")
        .map_err(|err| err.to_string())?
        .reply()
        .map_err(|err| err.to_string())?
        .atom;
    let event = ClientMessageEvent::new(
        32,
        handle.window.get(),
        state,
        [if topmost { 1 } else { 0 }, above, 0, 1, 0],
    );
    connection
        .send_event(
            false,
            screen.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )
        .map_err(|err| err.to_string())?
        .check()
        .map_err(|err| err.to_string())?;
    connection.flush().map_err(|err| err.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) fn set_topmost(_: &Window, _: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "windows")]
thread_local! {
    /// Active modal windows and the native windows they have disabled.
    static MODAL_TARGETS: std::cell::RefCell<std::collections::HashMap<isize, (usize, bool)>> =
        std::cell::RefCell::default();
    /// Per-modal target lists allow nested modal windows to balance enables.
    static MODAL_WINDOWS: std::cell::RefCell<std::collections::HashMap<isize, Vec<isize>>> =
        std::cell::RefCell::default();
}

#[cfg(target_os = "macos")]
thread_local! {
    /// Stack of app-modal NSViews and their NSWindow numbers. Only the top
    /// modal (and any native child windows it owns) may receive app input.
    static APPKIT_MODAL_WINDOWS: std::rc::Rc<std::cell::RefCell<Vec<(usize, isize)>>> =
        std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    /// One local monitor is shared by all nested modal windows.
    static APPKIT_MODAL_MONITOR: std::cell::RefCell<Option<objc2::rc::Retained<objc2::runtime::AnyObject>>> =
        std::cell::RefCell::new(None);
}

#[cfg(target_os = "macos")]
fn appkit_window_identity(window: &Window) -> Result<(usize, isize), String> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    let view_key = handle.ns_view.as_ptr() as usize;
    // SAFETY: GPUI returns its live NSView and this function runs on AppKit's thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or("GPUI view has no AppKit window")?;
    Ok((view_key, native.windowNumber() as isize))
}

#[cfg(target_os = "macos")]
fn install_appkit_modal_monitor() -> Result<(), String> {
    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSEventMask};
    use std::ptr::NonNull;

    let allowed_windows = APPKIT_MODAL_WINDOWS.with(std::rc::Rc::clone);
    APPKIT_MODAL_MONITOR.with_borrow_mut(|monitor| -> Result<(), String> {
        if monitor.is_some() {
            return Ok(());
        }

        let mask = NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseUp
            | NSEventMask::RightMouseDown
            | NSEventMask::RightMouseUp
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp
            | NSEventMask::MouseMoved
            | NSEventMask::LeftMouseDragged
            | NSEventMask::RightMouseDragged
            | NSEventMask::OtherMouseDragged
            | NSEventMask::MouseEntered
            | NSEventMask::MouseExited
            | NSEventMask::CursorUpdate
            | NSEventMask::KeyDown
            | NSEventMask::KeyUp
            | NSEventMask::FlagsChanged
            | NSEventMask::ScrollWheel
            | NSEventMask::TabletPoint
            | NSEventMask::TabletProximity
            | NSEventMask::Gesture
            | NSEventMask::Magnify
            | NSEventMask::Swipe
            | NSEventMask::Rotate
            | NSEventMask::BeginGesture
            | NSEventMask::EndGesture
            | NSEventMask::SmartMagnify
            | NSEventMask::Pressure
            | NSEventMask::DirectTouch
            | NSEventMask::ChangeMode
            | NSEventMask::MouseCancelled;
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let Some(main_thread) = MainThreadMarker::new() else {
                return event.as_ptr();
            };
            // SAFETY: AppKit supplies a live NSEvent for the duration of this block.
            let event_ref = unsafe { event.as_ref() };
            let Some(event_window) = event_ref.window(main_thread) else {
                return event.as_ptr();
            };
            let modal_windows = allowed_windows.borrow();
            let Some((_, active_modal)) = modal_windows.last() else {
                return event.as_ptr();
            };
            let mut current_window = Some(event_window);
            while let Some(window) = current_window {
                if window.windowNumber() as isize == *active_modal {
                    return event.as_ptr();
                }
                // Allow system/web-view panels owned by the active modal window.
                current_window = window.parentWindow();
            }
            std::ptr::null_mut()
        });
        // SAFETY: The block outlives registration through AppKit's retained
        // monitor token; it only observes AppKit events on the main thread.
        let token = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) }
            .ok_or_else(|| "AppKit did not create the modal event monitor".to_owned())?;
        *monitor = Some(token);
        Ok(())
    })
}

#[cfg(target_os = "macos")]
pub(super) fn apply(
    window: &Window,
    owner: Option<&Window>,
    topmost: bool,
    modal: bool,
) -> Result<(), String> {
    use objc2_app_kit::{NSModalPanelWindowLevel, NSView, NSWindowOrderingMode};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    // SAFETY: GPUI returns its live NSView on the AppKit thread. Retaining
    // the NSWindow keeps it alive only for this native configuration call.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or("GPUI view has no AppKit window")?;
    if let Some(owner) = owner {
        let owner_handle = HasWindowHandle::window_handle(owner).map_err(|err| err.to_string())?;
        let RawWindowHandle::AppKit(owner_handle) = owner_handle.as_raw() else {
            return Err("expected an AppKit owner handle".into());
        };
        // SAFETY: GPUI returns its live owner NSView on the AppKit thread.
        let owner_view = unsafe { owner_handle.ns_view.cast::<NSView>().as_ref() };
        let owner = owner_view
            .window()
            .ok_or("GPUI owner view has no AppKit window")?;
        // SAFETY: Both windows are live NSWindow instances on the AppKit thread.
        unsafe { owner.addChildWindow_ordered(&native, NSWindowOrderingMode::Above) };
    }
    if topmost || modal {
        // Qt Cocoa maps WindowStaysOnTopHint and ApplicationModal panels to
        // NSModalPanelWindowLevel. A non-blocking
        // local NSEvent monitor below enforces application modality without
        // entering AppKit's nested modal loop (which GPUI cannot pump).
        native.setLevel(NSModalPanelWindowLevel);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn set_visible(window: &Window, visible: bool) -> Result<bool, String> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    // SAFETY: GPUI returns its live NSView and this call runs on AppKit's thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or("GPUI view has no AppKit window")?;
    if visible {
        if native.isMiniaturized() {
            native.deminiaturize(None);
        }
        native.makeKeyAndOrderFront(None);
    } else {
        native.orderOut(None);
    }
    Ok(true)
}

#[cfg(target_os = "macos")]
pub(super) fn release_modal(window: &Window) -> Result<(), String> {
    use objc2_app_kit::NSEvent;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    // Use the stable borrowed NSView key captured during registration. The
    // NSView may already have been detached from its NSWindow during teardown.
    let view_key = handle.ns_view.as_ptr() as usize;

    let has_active_modals = APPKIT_MODAL_WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        windows.retain(|(key, _)| *key != view_key);
        !windows.is_empty()
    });
    if !has_active_modals {
        let monitor = APPKIT_MODAL_MONITOR.with_borrow_mut(|monitor| monitor.take());
        if let Some(monitor) = monitor {
            // SAFETY: `monitor` is the token returned by AppKit's local-monitor API.
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn begin_modal(window: &Window) -> Result<(), String> {
    let (view_key, window_number) = appkit_window_identity(window)?;
    APPKIT_MODAL_WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        if let Some(index) = windows.iter().position(|(key, _)| *key == view_key) {
            windows.remove(index);
        }
        windows.push((view_key, window_number));
    });
    install_appkit_modal_monitor()
}

/// Clear any AppKit modal filters left behind when a window was removed before
/// its deferred native configuration finished. The root only calls this after
/// all application-modal windows have closed.
#[cfg(target_os = "macos")]
pub(super) fn clear_modal_state() -> Result<(), String> {
    use objc2_app_kit::NSEvent;

    APPKIT_MODAL_WINDOWS.with(|windows| windows.borrow_mut().clear());
    if let Some(monitor) = APPKIT_MODAL_MONITOR.with_borrow_mut(|monitor| monitor.take()) {
        // SAFETY: This token is the AppKit monitor installed by this module.
        unsafe { NSEvent::removeMonitor(&monitor) };
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn clear_modal_state() -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn block_for_modal(_: &Window, _: &Window) -> Result<(), String> {
    // AppKit input filtering is registered once by `begin_modal`, independent
    // of how many other GPUI windows exist at the time the modal opens.
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn detach_owner(window: &Window) -> Result<(), String> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    // SAFETY: GPUI returns its live NSView and this runs on AppKit's thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or("GPUI view has no AppKit window")?;
    if let Some(owner) = native.parentWindow() {
        owner.removeChildWindow(&native);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn apply(
    window: &Window,
    owner: Option<&Window>,
    topmost: bool,
    _modal: bool,
) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, SetLastError},
        UI::WindowsAndMessaging::{
            GWLP_HWNDPARENT, HWND_TOP, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos,
        },
    };

    fn hwnd(window: &Window) -> Result<HWND, String> {
        match HasWindowHandle::window_handle(window)
            .map_err(|err| err.to_string())?
            .as_raw()
        {
            RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
            _ => Err("expected a Win32 window handle".into()),
        }
    }

    let window = hwnd(window)?;
    let mut owner_changed = false;
    if let Some(owner) = owner {
        let owner = hwnd(owner)?;
        // SAFETY: Both handles identify live GPUI top-level windows on this UI
        // thread. GWLP_HWNDPARENT sets the owner without reparenting the HWND.
        unsafe {
            SetLastError(0);
            if SetWindowLongPtrW(window, GWLP_HWNDPARENT, owner as isize) == 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(0) {
                    return Err(error.to_string());
                }
            }
        }
        owner_changed = true;
    }
    if topmost || owner_changed {
        // SAFETY: The GPUI window is still live on this thread. Preserve its
        // position, dimensions and activation when changing the z-order.
        let ok = unsafe {
            SetWindowPos(
                window,
                if topmost { HWND_TOPMOST } else { HWND_TOP },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn set_visible(window: &Window, visible: bool) -> Result<bool, String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("expected a Win32 window handle".into());
    };
    // SAFETY: The raw handle is borrowed from the live GPUI window.
    unsafe {
        ShowWindow(
            handle.hwnd.get() as _,
            if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
        )
    };
    Ok(true)
}

#[cfg(target_os = "windows")]
pub(super) fn block_for_modal(modal: &Window, target: &Window) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled},
    };

    fn hwnd(window: &Window) -> Result<HWND, String> {
        match HasWindowHandle::window_handle(window)
            .map_err(|err| err.to_string())?
            .as_raw()
        {
            RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
            _ => Err("expected a Win32 window handle".into()),
        }
    }

    let modal = hwnd(modal)? as isize;
    let target = hwnd(target)? as isize;
    if modal == target {
        return Ok(());
    }
    let already_blocked = MODAL_WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        let targets = windows.entry(modal).or_default();
        if targets.contains(&target) {
            true
        } else {
            targets.push(target);
            false
        }
    });
    if already_blocked {
        return Ok(());
    }

    MODAL_TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        if let Some((count, _)) = targets.get_mut(&target) {
            *count += 1;
        } else {
            // SAFETY: The HWND comes from a live GPUI window on the UI thread.
            let enabled = unsafe { IsWindowEnabled(target as HWND) != 0 };
            if enabled {
                // SAFETY: We restore this state when the last modal window closes.
                unsafe { EnableWindow(target as HWND, 0) };
            }
            targets.insert(target, (1, enabled));
        }
    });
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn release_modal(modal: &Window) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::EnableWindow};

    let handle = HasWindowHandle::window_handle(modal).map_err(|err| err.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("expected a Win32 window handle".into());
    };
    let modal = handle.hwnd.get() as isize;
    let targets = MODAL_WINDOWS.with(|windows| windows.borrow_mut().remove(&modal));
    let Some(targets) = targets else {
        return Ok(());
    };

    MODAL_TARGETS.with(|states| {
        let mut states = states.borrow_mut();
        for target in targets {
            let Some((count, _)) = states.get(&target) else {
                continue;
            };
            if *count <= 1 {
                let (_, was_enabled) = states.remove(&target).expect("modal target was present");
                if was_enabled {
                    // SAFETY: Re-enables only windows this adapter disabled.
                    unsafe { EnableWindow(target as HWND, 1) };
                }
            } else if let Some((count, _)) = states.get_mut(&target) {
                *count -= 1;
            }
        }
    });
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn detach_owner(window: &Window) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, SetLastError},
        UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW},
    };

    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("expected a Win32 window handle".into());
    };
    let hwnd = handle.hwnd.get() as HWND;
    // SAFETY: The GPUI window is still live and the owner pointer is cleared
    // before its transient relationship is released.
    unsafe {
        SetLastError(0);
        if SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0) == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(0) {
                return Err(error.to_string());
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn apply(
    window: &Window,
    owner: Option<&Window>,
    topmost: bool,
    modal: bool,
) -> Result<(), String> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, PropMode},
        wrapper::ConnectionExt as _,
        xcb_ffi::XCBConnection,
    };

    let display = window.display_handle().map_err(|err| err.to_string())?;
    let RawDisplayHandle::Xcb(display) = display.as_raw() else {
        // On Wayland the wl_surface handle does not expose the xdg_toplevel
        // owned by GPUI for set_parent or optional xdg-dialog configuration.
        return Ok(());
    };
    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::Xcb(handle) = handle.as_raw() else {
        return Err("expected an XCB window handle".into());
    };
    let window = handle.window.get();
    let Some(raw_connection) = display.connection else {
        return Err("GPUI did not provide its XCB connection".into());
    };
    // SAFETY: The GPUI display handle borrows the connection for this call.
    // The wrapper only sends requests; it does not own or disconnect it.
    let connection =
        unsafe { XCBConnection::from_raw_xcb_connection(raw_connection.as_ptr(), false) }
            .map_err(|err| err.to_string())?;
    let screen = connection
        .setup()
        .roots
        .get(display.screen as usize)
        .ok_or("invalid X11 screen")?;

    let mut has_owner = false;
    if let Some(owner) = owner {
        let owner = HasWindowHandle::window_handle(owner).map_err(|err| err.to_string())?;
        if let RawWindowHandle::Xcb(owner) = owner.as_raw() {
            connection
                .change_property32(
                    PropMode::REPLACE,
                    window,
                    AtomEnum::WM_TRANSIENT_FOR,
                    AtomEnum::WINDOW,
                    &[owner.window.get()],
                )
                .map_err(|err| err.to_string())?
                .check()
                .map_err(|err| err.to_string())?;
            has_owner = true;
        }
    }

    let state_name: &[u8] = if topmost {
        b"_NET_WM_STATE_ABOVE"
    } else if modal && has_owner {
        b"_NET_WM_STATE_MODAL"
    } else {
        return Ok(());
    };
    let intern = |name: &[u8]| {
        connection
            .intern_atom(false, name)
            .map_err(|err| err.to_string())?
            .reply()
            .map(|reply| reply.atom)
            .map_err(|err| err.to_string())
    };
    let event = ClientMessageEvent::new(
        32,
        window,
        intern(b"_NET_WM_STATE")?,
        [1, intern(state_name)?, 0, 1, 0],
    );
    connection
        .send_event(
            false,
            screen.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )
        .map_err(|err| err.to_string())?
        .check()
        .map_err(|err| err.to_string())
}

#[cfg(target_os = "linux")]
pub(super) fn set_visible(window: &Window, visible: bool) -> Result<bool, String> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt, xcb_ffi::XCBConnection};

    let display = window.display_handle().map_err(|err| err.to_string())?;
    let RawDisplayHandle::Xcb(display) = display.as_raw() else {
        // GPUI 0.3.0 exposes wl_surface but not its xdg_toplevel unmap/remap API.
        return Ok(false);
    };
    let handle = HasWindowHandle::window_handle(window).map_err(|err| err.to_string())?;
    let RawWindowHandle::Xcb(handle) = handle.as_raw() else {
        return Err("expected an XCB window handle".into());
    };
    let Some(raw_connection) = display.connection else {
        return Err("GPUI did not provide its XCB connection".into());
    };
    // SAFETY: This temporary wrapper borrows GPUI's connection and does not
    // disconnect it when dropped.
    let connection =
        unsafe { XCBConnection::from_raw_xcb_connection(raw_connection.as_ptr(), false) }
            .map_err(|err| err.to_string())?;
    if visible {
        connection.map_window(handle.window.get())
    } else {
        connection.unmap_window(handle.window.get())
    }
    .map_err(|err| err.to_string())?
    .check()
    .map_err(|err| err.to_string())?;
    connection.flush().map_err(|err| err.to_string())?;
    Ok(true)
}

#[cfg(target_os = "linux")]
pub(super) fn release_modal(_: &Window) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn block_for_modal(_: &Window, _: &Window) -> Result<(), String> {
    // X11's EWMH modal hint is applied in `apply`; Wayland has no portable
    // xdg-shell request to enforce application modality.
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn detach_owner(_: &Window) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) fn apply(_: &Window, _: Option<&Window>, _: bool, _: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) fn set_visible(_: &Window, _: bool) -> Result<bool, String> {
    Ok(false)
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) fn release_modal(_: &Window) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) fn block_for_modal(_: &Window, _: &Window) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) fn detach_owner(_: &Window) -> Result<(), String> {
    Ok(())
}
