//! Short-lived system WebView adapter, restored from the pre-e0dd3747 login
//! implementation. No tokens, OAuth exchange, or persistent browser context live here.

use std::{cell::RefCell, rc::Rc};

use gpui::Window;
#[cfg(not(target_os = "linux"))]
use gpui::px;
use wry::{NewWindowResponse, WebView, WebViewBuilder};
#[cfg(not(target_os = "linux"))]
use wry::{
    Rect,
    dpi::{LogicalPosition, LogicalSize},
};

#[derive(Default)]
pub(super) struct BrowserEvents {
    pub callback: Option<String>,
    pub closed: bool,
    stopped: bool,
}

/// Owns every native browser resource. The authentication view drops this
/// adapter on callback, error, cancellation, timeout and native-window closure.
pub(super) struct NativeLoginBrowser {
    webview: Option<WebView>,
    events: Rc<RefCell<BrowserEvents>>,
    #[cfg(target_os = "linux")]
    host: gtk::Window,
}

impl NativeLoginBrowser {
    pub fn new(
        window: &Window,
        url: &str,
        title: &str,
        events: Rc<RefCell<BrowserEvents>>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        use {gtk::prelude::*, wry::WebViewBuilderExtUnix};

        let navigation_events = events.clone();
        let builder = WebViewBuilder::new()
            .with_url(url)
            .with_incognito(true)
            .with_navigation_handler(move |target| {
                let mut events = navigation_events.borrow_mut();
                if events.stopped || events.callback.is_some() {
                    return false;
                }
                if crate::auth::is_nativeclient_callback(&target) {
                    events.callback = Some(target);
                    return false; // The authorization code never loads as a page.
                }
                url::Url::parse(&target).is_ok_and(|url| url.scheme() == "https")
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny);

        #[cfg(not(target_os = "linux"))]
        let webview = {
            let _ = title;
            builder
                .with_bounds(Self::bounds(window))
                .build_as_child(window)
                .map_err(|error| error.to_string())?
        };

        // Wry cannot embed in a GPUI wl_surface. Give WebKitGTK a real GTK
        // toplevel instead of resurrecting the old X11-only handle conversion.
        // The same owner below destroys both GTK and WebKit on completion.
        #[cfg(target_os = "linux")]
        let (webview, host) = {
            let _ = window;
            gtk::init().map_err(|error| error.to_string())?;
            let host = gtk::Window::new(gtk::WindowType::Toplevel);
            host.set_title(title);
            host.set_default_size(480, 600);
            host.set_modal(true);
            let close_events = events.clone();
            host.connect_delete_event(move |_, _| {
                close_events.borrow_mut().closed = true;
                gtk::glib::Propagation::Stop
            });
            let webview = match builder.build_gtk(&host) {
                Ok(webview) => webview,
                Err(error) => {
                    unsafe {
                        host.destroy();
                    }
                    return Err(error.to_string());
                }
            };
            host.show_all();
            (webview, host)
        };

        let _ = webview.focus();
        eprintln!("[auth-browser] state=created ephemeral=true");
        Ok(Self {
            webview: Some(webview),
            events,
            #[cfg(target_os = "linux")]
            host,
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn bounds(window: &Window) -> Rect {
        let size = window.viewport_size();
        // Preserve the native macOS traffic lights in the existing titlebar.
        let top = if cfg!(target_os = "macos") { 32.0 } else { 0.0 };
        Rect {
            position: LogicalPosition::new(0., top).into(),
            size: LogicalSize::new(
                (size.width / px(1.)) as f64,
                ((size.height / px(1.)) as f64 - top).max(1.),
            )
            .into(),
        }
    }

    pub fn resize(&self, window: &Window) {
        #[cfg(not(target_os = "linux"))]
        if let Some(webview) = &self.webview {
            let _ = webview.set_bounds(Self::bounds(window));
        }
        #[cfg(target_os = "linux")]
        let _ = window;
    }

    pub fn pump_events(&self) {
        #[cfg(target_os = "linux")]
        for _ in 0..32 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
    }

    pub fn focus(&self) {
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            self.host.present();
        }
        if let Some(webview) = &self.webview {
            let _ = webview.focus();
        }
    }
}

impl Drop for NativeLoginBrowser {
    fn drop(&mut self) {
        self.events.borrow_mut().stopped = true;
        if let Some(webview) = self.webview.take() {
            let _ = webview.set_visible(false);
            #[cfg(target_os = "macos")]
            {
                use wry::WebViewExtMacOS;
                let native = webview.webview();
                unsafe {
                    let _: () = objc2::msg_send![&*native, stopLoading];
                }
            }
            // Wry removes the WKWebView, closes the WebView2 controller or
            // destroys the WebKitGTK widget. Do this before its host disappears.
            drop(webview);
        }
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            unsafe {
                self.host.destroy();
            }
        }
        eprintln!("[auth-browser] state=destroyed");
    }
}
