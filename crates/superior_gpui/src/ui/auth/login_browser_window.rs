use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{Context, Render, Window, div, prelude::*, px, rgb};
#[cfg(target_os = "linux")]
use wry::raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
};
use wry::{
    NewWindowFeatures, NewWindowResponse, PageLoadEvent, Rect, WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize},
};

use super::authentication_window::AuthenticationIntent;
use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};

const LOAD_IDLE: u8 = 0;
const LOAD_STARTED: u8 = 1;
const LOAD_FINISHED: u8 = 2;
const PAGE_LOAD_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(target_os = "linux")]
const WEBVIEW_EVENT_INTERVAL: Duration = Duration::from_millis(16);
#[cfg(not(target_os = "linux"))]
const WEBVIEW_EVENT_INTERVAL: Duration = Duration::from_millis(100);

/// GPUI exposes its X11 window as XCB, while Wry's Linux child-WebView adapter
/// currently accepts an Xlib handle. The XID is shared by both APIs.
#[cfg(target_os = "linux")]
struct WryX11ParentWindow(u32);

#[cfg(target_os = "linux")]
impl HasWindowHandle for WryX11ParentWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = XlibWindowHandle::new(self.0 as _);
        // SAFETY: the XID belongs to the live GPUI window while this adapter is
        // used synchronously by `build_as_child` in `create_webview`.
        Ok(unsafe { WindowHandle::borrow_raw(handle.into()) })
    }
}

#[derive(Default)]
struct LoginBrowserSession {
    callback_started: AtomicBool,
    closing: AtomicBool,
    load_state: AtomicU8,
}

/// Temporary Microsoft sign-in window. Its WebView exists only for the life
/// of this window and is dropped before the GPUI window is removed.
pub struct LoginBrowserWindow {
    theme: Theme,
    locale: Locale,
    auth_url: String,
    webview: Option<WebView>,
    session: Arc<LoginBrowserSession>,
    intent_handler: Option<Rc<dyn Fn(AuthenticationIntent)>>,
    initialization_scheduled: bool,
    poller_started: bool,
    loading: bool,
    load_failed: bool,
    load_started_at: Option<Instant>,
    last_load_state: u8,
    last_intent: Option<AuthenticationIntent>,
}

impl LoginBrowserWindow {
    pub fn new(theme: Theme, locale: Locale, auth_url: String) -> Self {
        Self {
            theme,
            locale,
            auth_url,
            webview: None,
            session: Arc::new(LoginBrowserSession::default()),
            intent_handler: None,
            initialization_scheduled: false,
            poller_started: false,
            loading: true,
            load_failed: false,
            load_started_at: Some(Instant::now()),
            last_load_state: LOAD_IDLE,
            last_intent: None,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(AuthenticationIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_auth_url(&mut self, auth_url: String, cx: &mut Context<Self>) {
        if self.auth_url == auth_url {
            return;
        }
        self.auth_url = auth_url;
        self.session
            .callback_started
            .store(false, Ordering::Release);
        self.session.load_state.store(LOAD_IDLE, Ordering::Release);
        self.last_load_state = LOAD_IDLE;
        self.load_failed = false;
        self.loading = true;
        self.load_started_at = Some(Instant::now());
        if let Some(webview) = &self.webview {
            let _ = webview.load_url(&self.auth_url);
            let _ = webview.set_visible(false);
        }
        cx.notify();
    }

    pub fn close_for_app(&mut self) {
        self.session.closing.store(true, Ordering::Release);
        self.shutdown_webview();
    }

    pub fn window_was_closed(&mut self) {
        let should_cancel = !self.session.closing.load(Ordering::Acquire)
            && !self.session.callback_started.load(Ordering::Acquire);
        self.session.closing.store(true, Ordering::Release);
        self.shutdown_webview();
        if should_cancel {
            self.emit_intent(AuthenticationIntent::CancelSignIn);
        }
    }

    fn emit_intent(&mut self, intent: AuthenticationIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn shutdown_webview(&mut self) {
        self.webview.take();
    }

    fn create_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.webview.is_some() || self.session.closing.load(Ordering::Acquire) {
            return;
        }

        #[cfg(target_os = "linux")]
        let wry_x11_parent = {
            let x11_window = window
                .window_handle()
                .ok()
                .and_then(|handle| match handle.as_raw() {
                    RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
                    _ => None,
                });
            let Some(x11_window) = x11_window else {
                self.loading = false;
                self.load_failed = true;
                self.load_started_at = None;
                cx.notify();
                return;
            };
            if gtk::init().is_err() {
                self.loading = false;
                self.load_failed = true;
                self.load_started_at = None;
                cx.notify();
                return;
            }
            WryX11ParentWindow(x11_window)
        };

        let size = window.bounds().size;
        let bounds = Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new((size.width / px(1.)) as f64, (size.height / px(1.)) as f64)
                .into(),
        };
        let callback_session = self.session.clone();
        let callback_handler = self.intent_handler.clone();
        let load_session = self.session.clone();

        let builder = WebViewBuilder::new()
            .with_url(&self.auth_url)
            .with_bounds(bounds)
            .with_visible(false)
            .with_background_color((255, 255, 255, 255))
            .with_navigation_handler(move |target| {
                if is_nativeclient_callback(&target) {
                    if !callback_session
                        .callback_started
                        .swap(true, Ordering::AcqRel)
                        && let Some(handler) = &callback_handler
                    {
                        handler(AuthenticationIntent::CompleteSignIn(target));
                    }
                    return false;
                }

                url::Url::parse(&target).is_ok_and(|url| url.scheme().eq_ignore_ascii_case("https"))
            })
            .with_new_window_req_handler(|_: String, _: NewWindowFeatures| NewWindowResponse::Deny)
            .with_on_page_load_handler(move |event, _| match event {
                PageLoadEvent::Started => {
                    load_session
                        .load_state
                        .store(LOAD_STARTED, Ordering::Release);
                }
                PageLoadEvent::Finished => {
                    load_session
                        .load_state
                        .store(LOAD_FINISHED, Ordering::Release);
                }
            });
        #[cfg(target_os = "linux")]
        let result = builder.build_as_child(&wry_x11_parent);
        #[cfg(not(target_os = "linux"))]
        let result = builder.build_as_child(window);

        match result {
            Ok(webview) => {
                self.webview = Some(webview);
                self.loading = true;
                self.load_failed = false;
                self.load_started_at = Some(Instant::now());
                self.start_page_load_poller(cx);
            }
            Err(_) => {
                self.loading = false;
                self.load_failed = true;
                self.load_started_at = None;
            }
        }
        cx.notify();
    }

    fn start_page_load_poller(&mut self, cx: &mut Context<Self>) {
        if self.poller_started {
            return;
        }
        self.poller_started = true;
        let view = cx.entity().downgrade();
        cx.spawn(async move |_, cx: &mut gpui::AsyncApp| {
            loop {
                cx.background_executor().timer(WEBVIEW_EVENT_INTERVAL).await;
                #[cfg(target_os = "linux")]
                while gtk::events_pending() {
                    gtk::main_iteration_do(false);
                }
                match view.update(cx, |this, cx| {
                    this.poll_page_load(cx);
                    this.session.closing.load(Ordering::Acquire)
                }) {
                    Ok(true) | Err(_) => break,
                    Ok(false) => {}
                }
            }
        })
        .detach();
    }

    fn poll_page_load(&mut self, cx: &mut Context<Self>) {
        if self.session.closing.load(Ordering::Acquire) {
            return;
        }
        let load_state = self.session.load_state.load(Ordering::Acquire);
        if load_state != self.last_load_state {
            self.last_load_state = load_state;
            match load_state {
                LOAD_STARTED => {
                    self.loading = true;
                    self.load_failed = false;
                    self.load_started_at = Some(Instant::now());
                    if let Some(webview) = &self.webview {
                        let _ = webview.set_visible(false);
                    }
                    cx.notify();
                }
                LOAD_FINISHED => {
                    self.loading = false;
                    self.load_failed = false;
                    self.load_started_at = None;
                    if let Some(webview) = &self.webview {
                        let _ = webview.set_visible(true);
                        let _ = webview.focus();
                    }
                    cx.notify();
                }
                _ => {}
            }
        }

        if self.loading
            && !self.load_failed
            && self
                .load_started_at
                .is_some_and(|started| started.elapsed() >= PAGE_LOAD_TIMEOUT)
        {
            self.loading = false;
            self.load_failed = true;
            self.load_started_at = None;
            if let Some(webview) = &self.webview {
                let _ = webview.set_visible(false);
            }
            cx.notify();
        }
    }

    fn retry(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.load_failed = false;
        self.loading = true;
        self.load_started_at = Some(Instant::now());
        self.last_load_state = LOAD_IDLE;
        self.session.load_state.store(LOAD_IDLE, Ordering::Release);
        if let Some(webview) = &self.webview {
            let _ = webview.set_visible(false);
            let _ = webview.reload();
        } else {
            self.initialization_scheduled = false;
        }
        cx.notify();
    }
}

impl Render for LoginBrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.initialization_scheduled {
            self.initialization_scheduled = true;
            cx.on_next_frame(window, |this, window, cx| this.create_webview(window, cx));
        }

        let white = rgb(0xffffff);
        if !self.loading && !self.load_failed {
            return div()
                .size_full()
                .font(crate::ui::theme::application_ui_font())
                .bg(white);
        }

        let text = rgb(self.theme.text);
        let error = rgb(self.theme.color_rgb("startupDanger"));
        let status = if self.load_failed {
            tr(
                self.locale,
                "startup.genericError",
                "Não foi possível abrir a página de autenticação.",
            )
        } else {
            tr(self.locale, "startup.signingIn", "Entrando…")
        };

        div()
            .size_full()
            .font(crate::ui::theme::application_ui_font())
            .flex()
            .items_center()
            .justify_center()
            .bg(white)
            .child(
                div()
                    .w(px(360.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(14.))
                    .p(px(24.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(if self.load_failed { error } else { text })
                            .text_center()
                            .child(status),
                    )
                    .when(self.load_failed, |content| {
                        content.child(
                            div().flex().items_center().gap(px(10.)).child(
                                div()
                                    .id("login-browser-retry")
                                    .px(px(14.))
                                    .py(px(8.))
                                    .rounded(px(6.))
                                    .bg(rgb(self.theme.brand))
                                    .text_size(px(11.))
                                    .text_color(rgb(self.theme.color_rgb("startupOnBrand")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(Self::retry))
                                    .child(tr(self.locale, "startup.retry", "Tentar novamente")),
                            ),
                        )
                    }),
            )
    }
}

fn is_nativeclient_callback(target: &str) -> bool {
    let Ok(url) = url::Url::parse(target) else {
        return false;
    };
    url.scheme().eq_ignore_ascii_case("https")
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("login.microsoftonline.com"))
        && url
            .path()
            .eq_ignore_ascii_case("/common/oauth2/nativeclient")
}
