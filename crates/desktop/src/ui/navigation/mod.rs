mod account_menu;
mod app_rail;
mod app_top_bar;
mod notification_badge;
mod rail_preview;

pub use account_menu::{
    AccountMenuIntent, AccountMenuPage, AccountMenuView, ChatListSectionSetting,
};
pub use app_rail::{AppRailView, NavigationIntent, NavigationTarget};
#[cfg(target_os = "macos")]
pub(crate) use app_top_bar::mac_titlebar_double_click_action;
pub use app_top_bar::{AppTopBarView, TopBarIntent};
pub(crate) use rail_preview::open_rail_badge_preview_window;

pub(super) fn basic_tool_button_background(theme: crate::ui::theme::Theme) -> gpui::Rgba {
    let mut color = theme.color("surface2");
    // Qt Basic ToolButton renders the palette.button rectangle at 50%.
    color.a = 0.5;
    color
}

pub(super) fn basic_tool_button_pressed(
    theme: crate::ui::theme::Theme,
    appearance: gpui::WindowAppearance,
) -> gpui::Rgba {
    if cfg!(target_os = "macos") {
        let system_theme = crate::ui::theme::Theme::from_variant_for_appearance(
            crate::ui::theme::ThemeVariant::System,
            appearance,
        );
        return system_theme.color("nativeToolButtonPressed");
    }
    theme.color("line")
}
