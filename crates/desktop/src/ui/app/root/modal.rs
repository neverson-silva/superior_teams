use super::*;
use crate::ui::shared::ModalId;

impl AppRoot {
    pub(super) fn visible_modal_stack(&self, cx: &gpui::App) -> Vec<ModalId> {
        if self.screen != WindowScreen::Main {
            return Vec::new();
        }

        let mut active = Vec::with_capacity(30);
        if !self.search_results_visible {
            match self.page {
                NavigationTarget::Teams => {
                    active.extend(self.teams.read(cx).modal_stack_ids(cx));
                }
                NavigationTarget::Calendar
                | NavigationTarget::Activity
                | NavigationTarget::Settings => {}
                _ => active.extend(self.chat.read(cx).modal_stack_ids()),
            }
        }

        if self.profile_dialog.read(cx).visible {
            active.push(ModalId::UserProfile);
        }
        if self.directory_person_dialog.read(cx).visible {
            active.push(ModalId::DirectoryPerson);
        }
        if self.about_dialog.read(cx).visible {
            active.push(ModalId::About);
        }
        if self.message_attachment_preview_dialog.read(cx).visible {
            active.push(ModalId::AttachmentPreview);
        }
        if self.team_members_dialog.read(cx).visible {
            active.push(ModalId::TeamMembers);
        }
        if self.team_settings_dialog.read(cx).visible {
            active.push(ModalId::TeamSettings);
        }
        if self.team_tags_dialog.read(cx).visible {
            active.push(ModalId::TeamTags);
        }
        if self.calendar_event_dialog.read(cx).visible {
            active.push(ModalId::CalendarEvent);
        }
        if self.calendar_activity_dialog.read(cx).visible {
            active.push(ModalId::CalendarActivity);
        }
        if self.calendar_forward_dialog.read(cx).visible {
            active.push(ModalId::CalendarForward);
        }
        if self.schedule_dialog.read(cx).visible {
            active.push(ModalId::ScheduleMeeting);
        }
        if self.quick_meeting_dialog.read(cx).visible {
            active.push(ModalId::QuickMeeting);
        }
        if self.pending_calendar_delete.is_some() {
            active.push(ModalId::CalendarDelete);
        }
        if self.commander.read(cx).open {
            active.push(ModalId::GlobalCommander);
        }
        active
    }

    pub(super) fn dismiss_modal(&mut self, id: ModalId, cx: &mut Context<Self>) {
        match id {
            ModalId::ChatCardTask
            | ModalId::ChatRemoveHistory
            | ModalId::ChatLeaveConversation
            | ModalId::ChatMoveSection
            | ModalId::ChatSectionManager
            | ModalId::ChatMembers
            | ModalId::ChatPinnedMessages
            | ModalId::ChatSavedMessages
            | ModalId::ChatMentions
            | ModalId::ChatForwardMessage
            | ModalId::ChatEditMessage
            | ModalId::ChatDeleteMessage
            | ModalId::ChatNewConversation
            | ModalId::ChatRenameConversation => {
                self.chat.update(cx, |view, cx| view.dismiss_modal(id, cx))
            }
            ModalId::TeamsOverlay
            | ModalId::TeamChannelFilesDialog
            | ModalId::TeamChannelTabsDialog => {
                self.teams.update(cx, |view, cx| view.dismiss_modal(id, cx))
            }
            // Meeting dialogs belong to the separate MeetingView window root.
            ModalId::MeetingInvite | ModalId::MeetingScreenSource | ModalId::MeetingEffects => {}
            ModalId::UserProfile => self.profile_dialog.update(cx, |view, cx| view.close(cx)),
            ModalId::DirectoryPerson => self
                .directory_person_dialog
                .update(cx, |view, cx| view.close(cx)),
            ModalId::About => self.about_dialog.update(cx, |view, cx| view.close(cx)),
            ModalId::AttachmentPreview => self
                .message_attachment_preview_dialog
                .update(cx, |view, cx| view.close(cx)),
            ModalId::TeamMembers => self.team_members_dialog.update(cx, |view, _| view.close()),
            ModalId::TeamSettings => self.team_settings_dialog.update(cx, |view, _| view.close()),
            ModalId::TeamTags => self.team_tags_dialog.update(cx, |view, _| view.close()),
            ModalId::CalendarEvent => self
                .calendar_event_dialog
                .update(cx, |view, cx| view.dismiss_immediately(cx)),
            ModalId::CalendarActivity => self.calendar_activity_dialog.update(cx, |view, cx| {
                view.dismiss(cx);
            }),
            ModalId::CalendarForward => self.calendar_forward_dialog.update(cx, |view, cx| {
                view.close();
                cx.notify();
            }),
            ModalId::ScheduleMeeting => {
                self.schedule_dialog.update(cx, |view, cx| view.dismiss(cx))
            }
            ModalId::QuickMeeting => self
                .quick_meeting_dialog
                .update(cx, |view, cx| view.dismiss(cx)),
            ModalId::CalendarDelete => {
                self.pending_calendar_delete = None;
                cx.notify();
            }
            ModalId::GlobalCommander => self
                .commander
                .update(cx, |view, cx| view.set_open(false, cx)),
        }
    }

    fn modal_is_visible(&self, id: ModalId, cx: &gpui::App) -> bool {
        self.visible_modal_stack(cx).contains(&id)
    }

    pub(super) fn dismiss_top_modal_if_open(&mut self, id: ModalId, cx: &mut Context<Self>) {
        if self.modal_is_visible(id, cx) {
            self.dismiss_modal(id, cx);
        }
    }
}
