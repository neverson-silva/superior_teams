//! Isolated visual-validation harness for [`AppRailView`] notification badges.
//!
//! Invoked exclusively when `SUPERIOR_RAIL_BADGE_PREVIEW` is set in the
//! environment (`1` for wide 66 px rail, `narrow` for <900 px 56 px rail).
//! Zero backend, auth, or network code is touched.

use gpui::{
    App, Bounds, Context, Entity, Render, Window, WindowBounds, WindowOptions, div, prelude::*, px,
    rgb, size,
};

use super::{AppRailView, NavigationTarget};
use crate::ui::{
    i18n::{Locale, tr},
    theme::{Theme, ThemeVariant},
};

struct RailBadgePreview {
    ref_dark: Entity<AppRailView>,
    empty_dark: Entity<AppRailView>,
    swapped_dark: Entity<AppRailView>,
    ref_light: Entity<AppRailView>,
    locale: Locale,
}

impl RailBadgePreview {
    fn new(cx: &mut Context<Self>) -> Self {
        let locale = Locale::from_system();
        let ref_dark = cx.new(|_| {
            let mut rail = AppRailView::new(Theme::dark(), locale, NavigationTarget::Chat);
            rail.activity_unread_count = 10;
            rail.unread_count = 6;
            rail
        });
        let empty_dark = cx.new(|_| {
            let mut rail = AppRailView::new(Theme::dark(), locale, NavigationTarget::Chat);
            rail.activity_unread_count = 0;
            rail.unread_count = 0;
            rail
        });
        let swapped_dark = cx.new(|_| {
            let mut rail = AppRailView::new(Theme::dark(), locale, NavigationTarget::Activity);
            rail.activity_unread_count = 99;
            rail.unread_count = 1;
            rail
        });
        let ref_light = cx.new(|_| {
            let mut rail = AppRailView::new(
                Theme::from_variant(ThemeVariant::Light),
                locale,
                NavigationTarget::Chat,
            );
            rail.activity_unread_count = 10;
            rail.unread_count = 6;
            rail
        });
        Self {
            ref_dark,
            empty_dark,
            swapped_dark,
            ref_light,
            locale,
        }
    }

    fn column(label: gpui::SharedString, rail: Entity<AppRailView>, cx: &App) -> gpui::Div {
        let theme = rail.read(cx).theme;
        let background = theme.app_chrome_background(false);
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .h_full()
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme.color_rgb("muted")))
                    .child(label),
            )
            .child(div().flex_1().h_full().bg(background).child(rail))
    }
}

impl Render for RailBadgePreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.navigation.rail_preview.RailBadgePreview");
        let theme = Theme::dark();
        let locale = self.locale;
        div()
            .size_full()
            .bg(theme.color("appBg"))
            .font(crate::ui::theme::application_ui_font())
            .p(px(16.))
            .flex()
            .items_start()
            .gap(px(28.))
            .child(Self::column(
                tr(locale, "rail-preview.referenceCounts", "Ref 10 / 6"),
                self.ref_dark.clone(),
                cx,
            ))
            .child(Self::column(
                tr(locale, "rail-preview.noBadge", "No Badge"),
                self.empty_dark.clone(),
                cx,
            ))
            .child(Self::column(
                tr(locale, "rail-preview.activityCounts", "Act 99 / 1"),
                self.swapped_dark.clone(),
                cx,
            ))
            .child(Self::column(
                tr(locale, "rail-preview.lightCounts", "Light 10 / 6"),
                self.ref_light.clone(),
                cx,
            ))
    }
}

pub(crate) fn open_rail_badge_preview_window(cx: &mut App, narrow: bool) {
    let width = if narrow { 800. } else { 960. };
    let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(width), px(580.)), cx));
    let mut options = WindowOptions {
        window_bounds: Some(bounds),
        focus: true,
        show: true,
        ..Default::default()
    };
    let mut policy = crate::ui::windowing::WindowChromePolicy::current();
    policy.window_title = "SuperiorTeams Rail Badge Preview";
    policy.configure_window_options(&mut options);
    cx.activate(true);
    cx.spawn(async move |cx| {
        if let Err(err) = cx
            .open_window(options, move |window, cx| {
                let scale = window.scale_factor();
                #[cfg(target_os = "macos")]
                {
                    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                    if let Ok(handle) = window.window_handle()
                        && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
                    {
                        let view_ptr = appkit.ns_view.as_ptr() as *const objc2_app_kit::NSView;
                        let win_num = unsafe {
                            (*view_ptr)
                                .window()
                                .map(|win| win.windowNumber())
                                .unwrap_or(0)
                        };
                        println!("PREVIEW_WINDOW id={win_num} scale={scale} width={width}");
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    println!("PREVIEW_WINDOW id=0 scale={scale} width={width}");
                }
                cx.new(RailBadgePreview::new)
            })
            .await
        {
            eprintln!("rail_preview open_window error: {err}");
        }
    })
    .detach();
}
