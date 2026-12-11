mod account_menu;
mod app_rail;
mod app_top_bar;

pub use account_menu::{
    AccountMenuIntent, AccountMenuPage, AccountMenuView, localized_presence_label,
    normalize_presence,
};
pub use app_rail::{AppRailView, NavigationIntent, NavigationTarget};
#[cfg(target_os = "macos")]
pub(crate) use app_top_bar::mac_titlebar_double_click_action;
pub use app_top_bar::{AppTopBarView, TopBarIntent};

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
    // Qt Basic uses QPalette::Mid, which Cocoa supplies based on system
    // appearance independently of the selected application theme.
    if cfg!(target_os = "macos") {
        return gpui::rgb(match appearance {
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => 0x626262,
            _ => 0xbdbdbd,
        });
    }
    theme.color("line")
}
