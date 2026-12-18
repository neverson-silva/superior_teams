//! Event driven Windows system appearance observer.
//!
//! GPUI 0.3 reads `AppsUseLightTheme` when a window is created, but its Windows
//! backend does not currently forward registry appearance changes. Observe the
//! documented registry value directly so `ThemePreference::System` stays live.

use std::{ffi::c_void, thread};

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_NOTIFY_CHANGE_LAST_SET,
        REG_VALUE_TYPE, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue,
        RegOpenKeyExW,
    },
    System::Threading::{CreateEventW, WaitForSingleObject},
};

const PERSONALIZE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";

type SystemAppearance = crate::domain::appearance_settings::SystemAppearance;

pub(crate) fn watch_system_appearance() -> UnboundedReceiver<SystemAppearance> {
    let (sender, receiver) = unbounded_channel();
    let _ = thread::Builder::new()
        .name("superior-system-appearance".into())
        .spawn(move || unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let personalize_key = wide_nul(PERSONALIZE_KEY);
            let open_result = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                personalize_key.as_ptr(),
                0,
                KEY_NOTIFY | KEY_QUERY_VALUE,
                &mut key,
            );
            if open_result != 0 {
                return;
            }

            let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            if event.is_null() {
                RegCloseKey(key);
                return;
            }

            // Arm first and read second. The auto-reset event remembers changes
            // made while the value is being read, so no periodic checks are
            // needed and a quick system theme change cannot be lost.
            loop {
                let notified =
                    RegNotifyChangeKeyValue(key, 0, REG_NOTIFY_CHANGE_LAST_SET, event, 1);
                if notified != 0 {
                    break;
                }

                if let Some(appearance) = read_appearance(key) {
                    if sender.send(appearance).is_err() {
                        break;
                    }
                }

                if WaitForSingleObject(event, u32::MAX) != WAIT_OBJECT_0 {
                    break;
                }
            }

            CloseHandle(event);
            RegCloseKey(key);
        });
    receiver
}

unsafe fn read_appearance(key: HKEY) -> Option<SystemAppearance> {
    let value_name = wide_nul(APPS_USE_LIGHT_THEME);
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut value_type: REG_VALUE_TYPE = 0;
    // The value is a DWORD: nonzero means light app surfaces, zero means dark.
    let result = unsafe {
        RegGetValueW(
            key,
            std::ptr::null(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            &mut value_type,
            &mut value as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    (result == 0).then_some(if value == 0 {
        SystemAppearance::Dark
    } else {
        SystemAppearance::Light
    })
}

fn wide_nul(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
