use std::collections::HashMap;

use crate::ui::theme::Theme;
use gpui::{App, BoxShadow, FocusHandle, Hsla, Rgba, Window, point, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ModalId {
    ChatCardTask,
    ChatRemoveHistory,
    ChatLeaveConversation,
    ChatMoveSection,
    ChatSectionManager,
    ChatMembers,
    ChatPinnedMessages,
    ChatSavedMessages,
    ChatMentions,
    ChatForwardMessage,
    ChatEditMessage,
    ChatDeleteMessage,
    ChatNewConversation,
    ChatRenameConversation,
    TeamsOverlay,
    TeamChannelFilesDialog,
    TeamChannelTabsDialog,
    MeetingInvite,
    MeetingScreenSource,
    MeetingEffects,
    UserProfile,
    DirectoryPerson,
    About,
    AttachmentPreview,
    TeamMembers,
    TeamSettings,
    TeamTags,
    CalendarEvent,
    CalendarActivity,
    CalendarForward,
    ScheduleMeeting,
    QuickMeeting,
    CalendarDelete,
    GlobalCommander,
}

/// Per-window owner for the active blocking-dialog stack and focus return path.
/// The ordering supplied by the window root matches its actual element order,
/// so Escape always targets the dialog painted on top.
#[derive(Default)]
pub(crate) struct ModalManager {
    stack: Vec<ModalId>,
    focus_before: HashMap<ModalId, Option<FocusHandle>>,
    initial_focus: Option<FocusHandle>,
}

fn normalized_modal_stack(active_in_render_order: &[ModalId]) -> Vec<ModalId> {
    let mut stack = Vec::with_capacity(active_in_render_order.len());
    for id in active_in_render_order.iter().copied() {
        if !stack.contains(&id) {
            stack.push(id);
        }
    }
    stack
}

impl ModalManager {
    pub(crate) fn top(&self) -> Option<ModalId> {
        self.stack.last().copied()
    }

    pub(crate) fn synchronize(
        &mut self,
        active_in_render_order: &[ModalId],
        window: &mut Window,
        cx: &mut App,
    ) {
        let previous_stack = std::mem::take(&mut self.stack);
        let previous_top = previous_stack.last().copied();
        let next_stack = normalized_modal_stack(active_in_render_order);
        let next_top = next_stack.last().copied();
        if previous_top == next_top {
            // If a page-level dialog disappears behind a still-open root dialog,
            // rebase the upper dialog's return path instead of retaining a stale
            // focus handle from the removed page.
            for (index, removed) in previous_stack.iter().copied().enumerate().rev() {
                if next_stack.contains(&removed) {
                    continue;
                }
                let return_path = self.focus_before.remove(&removed);
                if let Some(next_active) = previous_stack
                    .iter()
                    .skip(index + 1)
                    .copied()
                    .find(|id| next_stack.contains(id))
                    && let Some(return_path) = return_path
                {
                    self.focus_before.insert(next_active, return_path);
                }
            }
            self.stack = next_stack;
            return;
        }

        let focused = window.focused(cx);
        if previous_stack.is_empty() && !next_stack.is_empty() {
            self.initial_focus = focused.clone();
        }

        let previous_top_closed = previous_top.filter(|id| !next_stack.contains(id));
        let mut return_focus = previous_top_closed
            .and_then(|id| self.focus_before.remove(&id))
            .flatten();
        for removed in previous_stack
            .iter()
            .copied()
            .filter(|id| Some(*id) != previous_top && !next_stack.contains(id))
        {
            self.focus_before.remove(&removed);
        }

        if let Some(next_top) = next_top {
            if !previous_stack.contains(&next_top) {
                self.focus_before
                    .insert(next_top, return_focus.clone().or(focused));
            }
            if let Some(focus) = return_focus.take() {
                window.focus(&focus, cx);
            }
        } else {
            if let Some(focus) = self.initial_focus.take().or(return_focus) {
                window.focus(&focus, cx);
            }
            self.focus_before.clear();
        }

        self.stack = next_stack;
    }
}

pub(crate) const MODAL_RADIUS: f32 = 8.;

/// Semantic full-window scrim used by blocking dialogs. Popovers, menus, and
/// non-modal overlays keep their own surface treatment.
pub(crate) fn modal_backdrop_color(theme: Theme) -> Rgba {
    theme.color("modalBackdrop")
}

pub(crate) fn modal_surface_color(theme: Theme) -> Rgba {
    theme.color("modalSurface")
}

pub(crate) fn modal_border_color(theme: Theme) -> u32 {
    theme.color_rgb("modalBorder")
}

pub(crate) fn modal_text_primary_color(theme: Theme) -> u32 {
    theme.color_rgb("modalTextPrimary")
}

pub(crate) fn modal_text_secondary_color(theme: Theme) -> u32 {
    theme.color_rgb("modalTextSecondary")
}

pub(crate) fn modal_divider_color(theme: Theme) -> u32 {
    theme.color_rgb("modalDivider")
}

pub(crate) fn modal_shadow(theme: Theme) -> Vec<BoxShadow> {
    let color: Hsla = theme.color("modalShadow").into();
    vec![BoxShadow {
        color,
        blur_radius: px(18.),
        spread_radius: px(0.),
        offset: point(px(0.), px(6.)),
        inset: false,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::ThemeVariant;

    #[test]
    fn backdrop_uses_light_scrim_in_dark_mode_and_dark_scrim_in_light_mode() {
        let dark = modal_backdrop_color(Theme::dark());
        assert!((dark.r - 1.0).abs() < f32::EPSILON);
        assert!((dark.g - 1.0).abs() < f32::EPSILON);
        assert!((dark.b - 1.0).abs() < f32::EPSILON);
        assert!((dark.a - 0.20).abs() < 0.001);

        let light = modal_backdrop_color(Theme::from_variant(ThemeVariant::Light));
        assert_eq!((light.r, light.g, light.b), (0.0, 0.0, 0.0));
        assert!((light.a - 0.25).abs() < 0.001);
    }

    #[test]
    fn modal_surface_tokens_remain_theme_specific() {
        let dark = Theme::dark();
        let light = Theme::from_variant(ThemeVariant::Light);

        assert_eq!(modal_surface_color(dark), gpui::rgb(0x252525));
        assert_eq!(modal_surface_color(light), gpui::rgb(0xffffff));
        assert_eq!(modal_border_color(dark), 0x484848);
        assert_eq!(modal_border_color(light), 0xd5d3d4);
        assert_eq!(MODAL_RADIUS, 8.0);
    }

    #[test]
    fn modal_stack_uses_window_render_order_and_deduplicates_entries() {
        let manager = ModalManager {
            stack: normalized_modal_stack(&[ModalId::About, ModalId::UserProfile, ModalId::About]),
            ..ModalManager::default()
        };

        assert_eq!(manager.top(), Some(ModalId::UserProfile));
        assert!(normalized_modal_stack(&[]).is_empty());
    }
}
