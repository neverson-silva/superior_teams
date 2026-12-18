//! Explicit theme boundary for standalone Fluent UI subtrees.

use gpui::prelude::*;
use gpui::{Div, Stateful, div};

use super::ComponentKind;
use crate::{ResolvedTheme, ThemeId, ThemeResolver};

/// Resolves a theme and applies its surface/text tokens at a subtree boundary.
/// Component views remain independent and receive the same `ResolvedTheme`.
pub struct FluentProvider {
    theme: ResolvedTheme,
}
impl FluentProvider {
    pub const KIND: ComponentKind = ComponentKind::FluentProvider;
    pub fn new(theme_id: ThemeId) -> Self {
        Self {
            theme: ThemeResolver.resolve(theme_id),
        }
    }
    pub fn from_theme(theme: ResolvedTheme) -> Self {
        Self { theme }
    }
    pub fn theme(&self) -> ResolvedTheme {
        self.theme
    }
    pub fn wrap(&self, content: impl IntoElement) -> Stateful<Div> {
        div()
            .id("fluent-provider")
            .size_full()
            .bg(self.theme.colors.background1.to_gpui())
            .text_color(self.theme.colors.foreground1.to_gpui())
            .child(content)
    }
}
