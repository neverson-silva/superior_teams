use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

use crate::application::notifications::{DesktopEvent, Notice};
use tokio::sync::mpsc::UnboundedSender;
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{
            Shell::{
                ITaskbarList3, QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState,
                SetCurrentProcessExplicitAppUserModelID, TaskbarList,
            },
            WindowsAndMessaging::{
                CreateIcon, DestroyIcon, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, HICON,
            },
        },
    },
    core::PCWSTR,
};

use super::native::NativeNotifications;

const APP_ID: &str = "SuperiorTeams.Desktop";

pub(crate) struct DesktopNotifications {
    events: UnboundedSender<DesktopEvent>,
    native: Option<NativeNotifications>,
}

impl DesktopNotifications {
    pub fn new(events: UnboundedSender<DesktopEvent>) -> Self {
        // This identifies the app's taskbar group; no Windows Toast APIs are
        // used for message or call notifications.
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide(APP_ID).as_ptr()));
        }
        Self {
            events,
            native: None,
        }
    }

    pub fn show(&mut self, notice: Notice) {
        if self.native.is_none() {
            match NativeNotifications::new(self.events.clone()) {
                Ok(native) => self.native = Some(native),
                Err(error) => {
                    eprintln!("[notification] native backend initialization failed: {error}");
                    let _ = self.events.send(DesktopEvent::Closed(notice.id));
                    return;
                }
            }
        }
        if let Some(native) = &mut self.native {
            native.show(notice);
        }
    }

    pub fn close(&mut self, id: &str) {
        if let Some(native) = &mut self.native {
            native.close(id);
        }
    }

    pub fn badge(&self, count: usize, hwnd: Option<usize>, attention: bool) {
        let Some(hwnd) = hwnd else { return };
        let hwnd = HWND(hwnd as _);
        // SAFETY: The taskbar receives the current live GPUI HWND. Shell copies
        // the overlay image, so the temporary HICON can be released immediately.
        unsafe {
            if let Ok(taskbar) =
                CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
            {
                let _ = taskbar.HrInit();
                let icon = if count == 0 {
                    HICON::default()
                } else {
                    unread_icon().unwrap_or_default()
                };
                let description = wide(count.to_string());
                let _ = taskbar.SetOverlayIcon(hwnd, icon, PCWSTR(description.as_ptr()));
                if !icon.is_invalid() {
                    let _ = DestroyIcon(icon);
                }
            }
            if attention && accepts_notifications() {
                let _ = FlashWindowEx(&FLASHWINFO {
                    cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                    hwnd,
                    dwFlags: FLASHW_TRAY,
                    uCount: 3,
                    dwTimeout: 0,
                });
            }
        }
    }
}

fn accepts_notifications() -> bool {
    // SAFETY: No pointers or caller-owned state are passed to this shell query.
    unsafe {
        SHQueryUserNotificationState().map_or(true, |state| state == QUNS_ACCEPTS_NOTIFICATIONS)
    }
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

fn unread_icon() -> windows::core::Result<HICON> {
    let mut mask = [0xff; 32];
    let mut pixels = [0_u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let dx = x as i32 * 2 - 15;
            let dy = y as i32 * 2 - 15;
            if dx * dx + dy * dy <= 196 {
                mask[y * 2 + x / 8] &= !(0x80 >> (x % 8));
                let i = (y * 16 + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[0x36, 0x3e, 0xd1, 0xff]);
            }
        }
    }
    // SAFETY: The mask and color arrays match the 16x16 dimensions and bit depths.
    unsafe { CreateIcon(None, 16, 16, 1, 32, mask.as_ptr(), pixels.as_ptr()) }
}
