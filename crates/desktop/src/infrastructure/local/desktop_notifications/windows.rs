use std::{collections::HashMap, ffi::OsStr, os::windows::ffi::OsStrExt, path::PathBuf};

use tokio::sync::mpsc::UnboundedSender;
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{
        ToastActivatedEventArgs, ToastDismissalReason, ToastDismissedEventArgs,
        ToastFailedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
    },
    Win32::{
        Foundation::{HWND, PROPERTYKEY},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile,
                StructuredStorage::PROPVARIANT,
            },
            Variant::VT_LPWSTR,
        },
        UI::{
            Shell::{
                IShellLinkW, ITaskbarList3, PropertiesSystem::IPropertyStore,
                QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState,
                SetCurrentProcessExplicitAppUserModelID, ShellLink, TaskbarList,
            },
            WindowsAndMessaging::{
                CreateIcon, DestroyIcon, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, HICON,
            },
        },
    },
    core::{GUID, HSTRING, IInspectable, Interface, PCWSTR, PWSTR},
};

use crate::application::notifications::{DesktopEvent, Notice};

const APP_ID: &str = "SuperiorTeams.Desktop";
const GROUP: &str = "superior";
const APP_ID_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

pub(crate) struct DesktopNotifications {
    events: UnboundedSender<DesktopEvent>,
    notifier: Option<ToastNotifier>,
    toasts: HashMap<String, ToastNotification>,
}

impl DesktopNotifications {
    pub fn new(events: UnboundedSender<DesktopEvent>) -> Self {
        // SAFETY: The GPUI Windows UI thread owns the COM apartment. The terminated
        // AppUserModelID stays valid for the duration of this call.
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide(APP_ID).as_ptr()));
        }
        Self {
            events,
            notifier: None,
            toasts: HashMap::new(),
        }
    }

    pub fn show(&mut self, notice: Notice) {
        let id = notice.id.clone();
        // Let the shell apply per-app notification and Focus Assist rules. The
        // shell state also prevents our separate taskbar cue during quiet modes.
        if !notice.call && !accepts_notifications() {
            let _ = self.events.send(DesktopEvent::Closed(id));
            return;
        }
        match self.show_native(notice) {
            Ok(()) => {
                let _ = self.events.send(DesktopEvent::Shown(id));
            }
            Err(error) => {
                eprintln!("[desktop-notifications] Windows toast: {error}");
                let _ = self.events.send(DesktopEvent::Closed(id));
            }
        }
    }

    fn show_native(&mut self, notice: Notice) -> windows::core::Result<()> {
        if self.notifier.is_none() {
            register_start_menu_shortcut()?;
            self.notifier = Some(ToastNotificationManager::CreateToastNotifierWithId(
                &HSTRING::from(APP_ID),
            )?);
        }
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(&notice)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetTag(&HSTRING::from(&notice.id[..16]))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        let id = notice.id.clone();
        let events = self.events.clone();
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, args| {
                let args = args.ok()?.cast::<ToastActivatedEventArgs>()?;
                let action = args.Arguments()?.to_string();
                let reply = args
                    .UserInput()
                    .ok()
                    .and_then(|input| input.Lookup(&HSTRING::from("message")).ok())
                    .and_then(|value| value.cast::<windows::Foundation::IPropertyValue>().ok())
                    .and_then(|value| value.GetString().ok())
                    .map(|text| text.to_string());
                let _ = events.send(DesktopEvent::Action {
                    id: id.clone(),
                    action,
                    reply,
                });
                Ok(())
            },
        ))?;
        let id = notice.id.clone();
        let events = self.events.clone();
        toast.Dismissed(&TypedEventHandler::<
            ToastNotification,
            ToastDismissedEventArgs,
        >::new(move |_, args| {
            if args.ok()?.Reason()? == ToastDismissalReason::UserCanceled {
                let _ = events.send(DesktopEvent::Closed(id.clone()));
            }
            Ok(())
        }))?;
        let id = notice.id.clone();
        let events = self.events.clone();
        toast.Failed(
            &TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(move |_, _| {
                let _ = events.send(DesktopEvent::Closed(id.clone()));
                Ok(())
            }),
        )?;
        self.notifier
            .as_ref()
            .expect("notifier initialized")
            .Show(&toast)?;
        self.toasts.insert(notice.id, toast);
        Ok(())
    }

    pub fn close(&mut self, id: &str) {
        if let Some(toast) = self.toasts.remove(id)
            && let Some(notifier) = &self.notifier
        {
            let _ = notifier.Hide(&toast);
            if let Ok(history) = ToastNotificationManager::History() {
                let _ = history.RemoveGroupedTagWithId(
                    &HSTRING::from(&id[..16]),
                    &HSTRING::from(GROUP),
                    &HSTRING::from(APP_ID),
                );
            }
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

impl Drop for DesktopNotifications {
    fn drop(&mut self) {
        for id in self.toasts.keys().cloned().collect::<Vec<_>>() {
            self.close(&id);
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

fn register_start_menu_shortcut() -> windows::core::Result<()> {
    let appdata = std::env::var_os("APPDATA").ok_or_else(windows::core::Error::from_thread)?;
    let programs = PathBuf::from(appdata).join("Microsoft/Windows/Start Menu/Programs");
    let shortcut = programs.join("Superior Teams.lnk");
    if shortcut.exists() {
        return Ok(());
    }
    let executable = wide(std::env::current_exe()?);
    let destination = wide(shortcut);
    let mut app_id = wide(APP_ID);
    // SAFETY: IShellLinkW and IPropertyStore copy the supplied UTF-16 values
    // synchronously. This borrowed LPWSTR variant must not be cleared by us.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(executable.as_ptr()))?;
        let properties = link.cast::<IPropertyStore>()?;
        let mut property = PROPVARIANT::default();
        let value = &mut *property.Anonymous.Anonymous;
        value.vt = VT_LPWSTR;
        value.Anonymous.pwszVal = PWSTR(app_id.as_mut_ptr());
        properties.SetValue(&APP_ID_KEY, &property)?;
        properties.Commit()?;
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(destination.as_ptr()), true)
    }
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

fn xml_escape(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn toast_xml(notice: &Notice) -> String {
    let scenario = if notice.call {
        r#" scenario="incomingCall""#
    } else {
        ""
    };
    let mut xml =
        format!(r#"<toast launch="default"{scenario}><visual><binding template="ToastGeneric">"#);
    if !notice.title.is_empty() {
        xml.push_str(&format!("<text>{}</text>", xml_escape(&notice.title)));
    }
    xml.push_str(&format!(
        "<text>{}</text></binding></visual><actions>",
        xml_escape(&notice.body)
    ));
    if !notice.call && notice.actions.iter().any(|(action, _)| *action == "reply") {
        xml.push_str(r#"<input id="message" type="text"/>"#);
    }
    for (action, label) in &notice.actions {
        let input = if *action == "reply" {
            r#" hint-inputId="message""#
        } else {
            ""
        };
        xml.push_str(&format!(
            r#"<action content="{}" arguments="{action}" activationType="foreground"{input}/>"#,
            xml_escape(label)
        ));
    }
    xml.push_str("</actions>");
    if !notice.sound {
        xml.push_str(r#"<audio silent="true"/>"#);
    } else if notice.call {
        xml.push_str(r#"<audio src="ms-winsoundevent:Notification.Looping.Call" loop="true"/>"#);
    }
    xml.push_str("</toast>");
    xml
}
