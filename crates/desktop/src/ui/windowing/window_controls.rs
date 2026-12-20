use gpui::{App, ClickEvent, Window, div, prelude::*, px, rgb, svg};

#[cfg(not(target_os = "linux"))]
use crate::ui::assets::{fluent_icon, minimize_window_glyph};
use crate::ui::{
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};

use super::WindowChromePolicy;

#[derive(Clone, Copy)]
pub(crate) enum WindowControlIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[cfg(target_os = "linux")]
const ORCA_MINIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M0 5h10v1H0z" fill="currentColor"/></svg>"#;
#[cfg(target_os = "linux")]
const ORCA_MAXIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M0 0v10h10V0H0zm9 9H1V1h8v8z" fill="currentColor"/></svg>"#;
#[cfg(target_os = "linux")]
const ORCA_RESTORE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M2 0v2H0v8h8V8h2V0H2zm6 9H1V3h7v6zM9 7H8V2H3V1h6v6z" fill="currentColor"/></svg>"#;
#[cfg(target_os = "linux")]
const ORCA_CLOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M1 0L0 1l4 4-4 4 1 1 4-4 4 4 1-1-4-4 4-4-1-1-4 4-4-4z" fill="currentColor"/></svg>"#;

#[cfg(target_os = "linux")]
pub(crate) fn window_control_icon(
    icon: WindowControlIcon,
    theme: Theme,
    _tone: &str,
) -> gpui::AnyElement {
    let data = match icon {
        WindowControlIcon::Minimize => ORCA_MINIMIZE_SVG,
        WindowControlIcon::Maximize => ORCA_MAXIMIZE_SVG,
        WindowControlIcon::Restore => ORCA_RESTORE_SVG,
        WindowControlIcon::Close => ORCA_CLOSE_SVG,
    };
    svg()
        .data(data)
        .size(px(10.))
        .text_color(rgb(theme.text))
        .into_any_element()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn window_control_icon(
    icon: WindowControlIcon,
    theme: Theme,
    tone: &str,
) -> gpui::AnyElement {
    match icon {
        WindowControlIcon::Minimize => minimize_window_glyph(theme.text, 12.),
        WindowControlIcon::Maximize => fluent_icon("MaximizeRegular", tone, 14.),
        WindowControlIcon::Restore => restore_window_glyph(theme.text, 14.),
        WindowControlIcon::Close => fluent_icon("DismissRegular", tone, 15.),
    }
}

#[cfg(not(target_os = "linux"))]
const RESTORE_WINDOW_FALLBACK_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">
<path fill-rule="evenodd" d="M7.5 1.5h6A1.5 1.5 0 0 1 15 3v6a1.5 1.5 0 0 1-1.5 1.5H13V9h.5V3h-6v.5H6V3a1.5 1.5 0 0 1 1.5-1.5Zm-4 4h6A1.5 1.5 0 0 1 11 7v6a1.5 1.5 0 0 1-1.5 1.5h-6A1.5 1.5 0 0 1 2 13V7a1.5 1.5 0 0 1 1.5-1.5Zm0 1.5A.5.5 0 0 0 3 7.5V13c0 .276.224.5.5.5h6a.5.5 0 0 0 .5-.5V7.5a.5.5 0 0 0-.5-.5h-6Z"/>
</svg>"#;

#[cfg(not(target_os = "linux"))]
fn restore_window_glyph(color: u32, size: f32) -> gpui::AnyElement {
    svg()
        .data(RESTORE_WINDOW_FALLBACK_SVG)
        .size(px(size))
        .text_color(rgb(color))
        .into_any_element()
}

pub(crate) fn uses_client_titlebar(window: &Window) -> bool {
    WindowChromePolicy::current().uses_client_titlebar_controls(window)
}

pub(crate) fn uses_custom_titlebar_layout(window: &Window) -> bool {
    WindowChromePolicy::current().custom_titlebar_visible(window)
}

pub(crate) fn app_titlebar_height(window: &Window) -> gpui::Pixels {
    WindowChromePolicy::current().app_titlebar_height(window)
}

pub(crate) fn app_rail_width(window: &Window) -> gpui::Pixels {
    WindowChromePolicy::current().app_rail_width(window)
}

pub(crate) fn uses_rounded_application_shell(window: &Window) -> bool {
    (cfg!(target_os = "linux") || cfg!(target_os = "windows")) && uses_client_titlebar(window)
}

pub(crate) fn window_control_surface(theme: Theme, button: gpui::Div) -> gpui::Div {
    button.when(cfg!(target_os = "linux"), |button| {
        button
            .size(px(24.))
            .rounded_full()
            .bg(rgb(theme.color_rgb("surface3")))
            .hover(move |style| style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover"))))
    })
}

pub(crate) fn client_window_controls(
    theme: Theme,
    locale: Locale,
    window: &Window,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let icon_tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    };
    let button = |id, icon, label: gpui::SharedString, action: fn(&mut Window)| {
        window_button(theme, id, icon, label).on_click(move |_, window, _| action(window))
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if cfg!(target_os = "linux") { 8. } else { 2. }))
        .when(window.is_minimizable(), |controls| {
            controls.child(button(
                "window-minimize",
                window_control_icon(WindowControlIcon::Minimize, theme, icon_tone),
                tr(locale, "top-bar.minimize", "Minimizar"),
                |window| window.minimize_window(),
            ))
        })
        .when(window.is_resizable(), |controls| {
            controls.child(button(
                "window-size-toggle",
                window_control_icon(
                    if window.is_maximized() {
                        WindowControlIcon::Restore
                    } else {
                        WindowControlIcon::Maximize
                    },
                    theme,
                    icon_tone,
                ),
                if window.is_maximized() {
                    tr(locale, "meeting.windowRestore", "Restaurar janela")
                } else {
                    tr(locale, "top-bar.maximize", "Maximizar")
                },
                |window| window.zoom_window(),
            ))
        })
        .child(
            window_button(
                theme,
                "window-close",
                window_control_icon(WindowControlIcon::Close, theme, icon_tone),
                tr(locale, "top-bar.close", "Fechar"),
            )
            .on_click(close),
        )
}

fn window_button(
    theme: Theme,
    id: &'static str,
    icon: gpui::AnyElement,
    label: gpui::SharedString,
) -> gpui::Stateful<gpui::Div> {
    window_control_surface(theme, div().w(px(32.)).h(px(26.)))
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .when(!cfg!(target_os = "linux"), |button| button.rounded_sm())
        .cursor_pointer()
        .when(!cfg!(target_os = "linux"), |button| {
            button.hover(move |style| style.bg(rgb(theme.color_rgb("meetingPrejoinControlHover"))))
        })
        .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, label.clone())).into())
        .child(icon)
}
