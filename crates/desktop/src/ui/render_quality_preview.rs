//! Read-only native window for checking the shared small-icon and presence pipeline.
//! Run with `cargo run --manifest-path crates/desktop/Cargo.toml --example render_quality_preview`.
//! It does not open the app backend.

use gpui::{
    App, Bounds, Context, Render, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb,
    size,
};

use crate::ui::{
    assets::fluent_icon,
    chat::avatar_presence_badge,
    i18n::{Locale, tr, tr_args},
    presence_badge::PresenceBadgeVariant,
    theme::Theme,
    windowing::WindowChromePolicy,
};

struct RenderQualityPreview {
    theme: Theme,
    scale_factor: f32,
    locale: Locale,
}

impl Render for RenderQualityPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.render_quality_preview.RenderQualityPreview");
        let theme = self.theme;
        let locale = self.locale;
        let scale_label = format!("{:.2}", self.scale_factor);
        let icon_tone = if theme.is_dark { "muted" } else { "light" };
        let header_icons = [
            ("CalendarMonthRegular", 18.),
            ("SearchRegular", 18.),
            ("PersonAddRegular", 18.),
            ("PanelRightExpandRegular", 18.),
            ("Apps24Regular", 18.),
            ("MoreHorizontalRegular", 18.),
        ];
        let small_icons = [
            ("SearchRegular", 13.),
            ("PersonAddRegular", 15.),
            ("PanelRightExpandRegular", 17.),
            ("Apps24Regular", 18.),
            ("CalendarMonthRegular", 20.),
            ("MoreHorizontalRegular", 24.),
        ];

        div()
            .size_full()
            .bg(rgb(theme.background))
            .text_color(rgb(theme.text))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .h(px(58.))
                    .flex_none()
                    .rounded(px(6.))
                    .bg(rgb(theme.surface))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(locale, "app-rail.chat", "Chat")),
                    )
                    .child(div().flex().items_center().gap(px(3.)).children(
                        header_icons.into_iter().map(|(name, size)| {
                            div()
                                .size(px(32.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(fluent_icon(name, icon_tone, size))
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(
                        div()
                            .w(px(400.))
                            .h(px(202.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(rgb(theme.surface))
                            .p(px(18.))
                            .flex()
                            .flex_col()
                            .gap(px(22.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        locale,
                                        "render-preview.chatMessageMetrics",
                                        "ChatMessage · avatar 30 px · badge 10 px",
                                    )),
                            )
                            .child(div().flex().items_start().justify_between().children([
                                presence_sample(
                                    theme,
                                    tr(locale, "top-bar.presence.available", "Disponível"),
                                    "online",
                                    "NV",
                                    PresenceBadgeVariant::ChatMessage,
                                    theme.avatar_palette_color(0),
                                ),
                                presence_sample(
                                    theme,
                                    tr(locale, "top-bar.presence.busy", "Ocupado"),
                                    "busy",
                                    "RA",
                                    PresenceBadgeVariant::ChatMessage,
                                    theme.avatar_palette_color(1),
                                ),
                                presence_sample(
                                    theme,
                                    tr(locale, "top-bar.presence.away", "Ausente"),
                                    "away",
                                    "VH",
                                    PresenceBadgeVariant::ChatMessage,
                                    theme.avatar_palette_color(2),
                                ),
                                presence_sample(
                                    theme,
                                    tr(locale, "top-bar.presence.dnd", "Não perturbe"),
                                    "dnd",
                                    "ND",
                                    PresenceBadgeVariant::ChatMessage,
                                    theme.avatar_palette_color(3),
                                ),
                                presence_sample(
                                    theme,
                                    tr(locale, "top-bar.presence.offline", "Offline"),
                                    "offline",
                                    "CL",
                                    PresenceBadgeVariant::ChatMessage,
                                    theme.avatar_palette_color(4),
                                ),
                            ]))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.muted))
                                            .child(tr(locale, "profile-hover.profile", "Perfil")),
                                    )
                                    .child(profile_sample(theme)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(202.))
                            .rounded(px(6.))
                            .bg(rgb(theme.surface))
                            .p(px(18.))
                            .flex()
                            .flex_col()
                            .gap(px(18.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        locale,
                                        "render-preview.fluentMetrics",
                                        "Ícones Fluent · dimensões originais",
                                    )),
                            )
                            .child(div().flex().items_center().justify_between().children(
                                small_icons.into_iter().map(|(name, size)| {
                                    div()
                                        .size(px(36.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(fluent_icon(name, icon_tone, size))
                                }),
                            ))
                            .child(div().text_size(px(12.)).text_color(rgb(theme.muted)).child(
                                tr_args(
                                    locale,
                                    "render-preview.scale",
                                    "Escala de janela GPUI: {scale}×",
                                    [("scale", scale_label.as_str())],
                                ),
                            )),
                    ),
            )
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .rounded(px(6.))
                    .bg(rgb(theme.surface))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(profile_sample(theme))
                    .child(div().text_size(px(13.)).child(tr(
                        locale,
                        "render-preview.myProfile",
                        "Meu perfil",
                    )))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "render-preview.screenshotHint",
                                "Use o screenshot desta janela para inspeção em escala 1:1.",
                            )),
                    ),
            )
    }
}

fn presence_sample(
    theme: Theme,
    label: SharedString,
    presence: &'static str,
    initials: &'static str,
    variant: PresenceBadgeVariant,
    avatar_color: u32,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .relative()
                .size(px(30.))
                .rounded_full()
                .bg(rgb(avatar_color))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(9.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme.color_rgb("textOnAccent")))
                .child(initials)
                .child(
                    avatar_presence_badge(theme, presence, variant, theme.color_rgb("surface1"))
                        .absolute()
                        .right_0()
                        .bottom_0(),
                ),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}

fn profile_sample(theme: Theme) -> gpui::Div {
    div()
        .relative()
        .size(px(28.))
        .rounded_full()
        .bg(rgb(theme.color_rgb("brandBright")))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(theme.color_rgb("textOnAccent")))
        .child("NV")
        .child(
            avatar_presence_badge(
                theme,
                "online",
                PresenceBadgeVariant::TopBar,
                theme.color_rgb("appRailMaterial"),
            )
            .absolute()
            .right_0()
            .bottom_0(),
        )
}

pub(crate) fn open_render_quality_preview_window(cx: &mut App) {
    let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(940.), px(400.)), cx));
    let mut options = WindowOptions {
        window_bounds: Some(bounds),
        focus: true,
        show: true,
        ..Default::default()
    };
    let mut policy = WindowChromePolicy::current();
    policy.window_title = "Superior Teams Render Quality Preview";
    policy.configure_window_options(&mut options);
    cx.activate(true);
    cx.spawn(async move |cx| {
        if let Err(err) = cx
            .open_window(options, move |window, cx| {
                let scale_factor = window.scale_factor();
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
                        println!("RENDER_QUALITY_PREVIEW id={win_num} scale={scale_factor}");
                    }
                }
                cx.new(|_| RenderQualityPreview {
                    theme: Theme::dark(),
                    scale_factor,
                    locale: Locale::from_system(),
                })
            })
            .await
        {
            eprintln!("render_quality_preview open_window error: {err}");
        }
    })
    .detach();
}
