//! Small application boundary for general client settings.
//!
//! The shell owns persistence and platform effects. This service applies
//! typed, single-setting changes and returns a complete state snapshot so
//! interested views can update without per-setting subscriptions.

use crate::domain::appearance_settings::{AppearanceSettings, AppearanceSettingsChange};
use crate::domain::general_settings::{GeneralSettings, GeneralSettingsChange};

#[derive(Clone, Copy, Debug, Default)]
pub struct SettingsApplicationService;

impl SettingsApplicationService {
    pub fn apply_appearance(
        &self,
        current: &AppearanceSettings,
        change: AppearanceSettingsChange,
    ) -> AppearanceSettings {
        let mut next = current.clone();
        match change {
            AppearanceSettingsChange::IncomingCallGlass(enabled) => {
                next.incoming_call_glass = enabled
            }
            AppearanceSettingsChange::Theme(theme) => next.theme = theme,
            AppearanceSettingsChange::AlwaysDarkMeetings(enabled) => {
                next.always_dark_meetings = enabled;
            }
            AppearanceSettingsChange::EmojiSkinTone(tone) => next.emoji_skin_tone = tone,
            AppearanceSettingsChange::AppRailShowLabels(enabled) => {
                next.app_rail_show_labels = enabled;
            }
            AppearanceSettingsChange::AppRailAutoCollapse(enabled) => {
                next.app_rail_auto_collapse = enabled;
            }
        }
        next.migrate()
    }

    pub fn apply(
        &self,
        current: &GeneralSettings,
        change: GeneralSettingsChange,
    ) -> GeneralSettings {
        let mut next = current.clone();
        match change {
            GeneralSettingsChange::StartOnLogin(enabled) => {
                next.start_on_login = enabled;
                if !enabled {
                    next.start_in_background = false;
                }
            }
            GeneralSettingsChange::StartInBackground(enabled) => {
                next.start_in_background = enabled;
            }
            GeneralSettingsChange::ConfirmLeaveMeeting(enabled) => {
                next.confirm_leave_meeting = enabled;
            }
            GeneralSettingsChange::ShowMenuBarExtension(enabled) => {
                next.show_menu_bar_extension = enabled;
                if !enabled {
                    next.start_in_background = false;
                }
            }
        }
        next.migrate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_only_the_requested_preference() {
        let service = SettingsApplicationService;
        let original = GeneralSettings::default();
        let updated = service.apply(&original, GeneralSettingsChange::ConfirmLeaveMeeting(true));

        assert!(updated.confirm_leave_meeting);
        assert_eq!(
            updated.show_menu_bar_extension,
            original.show_menu_bar_extension
        );
        assert_eq!(updated.application_language, original.application_language);
        assert_eq!(
            updated.schema_version,
            crate::domain::general_settings::GENERAL_SETTINGS_SCHEMA_VERSION
        );
    }

    #[test]
    fn menu_bar_change_does_not_mutate_meeting_settings() {
        let service = SettingsApplicationService;
        let original = GeneralSettings {
            confirm_leave_meeting: true,
            ..GeneralSettings::default()
        };
        let updated = service.apply(
            &original,
            GeneralSettingsChange::ShowMenuBarExtension(false),
        );

        assert!(!updated.show_menu_bar_extension);
        assert!(updated.confirm_leave_meeting);
    }

    #[test]
    fn appearance_changes_only_the_requested_preference() {
        use crate::domain::appearance_settings::{EmojiSkinTone, ThemePreference};

        let service = SettingsApplicationService;
        let original = AppearanceSettings::default();
        let updated = service.apply_appearance(
            &original,
            AppearanceSettingsChange::Theme(ThemePreference::Classic),
        );
        assert_eq!(updated.theme, ThemePreference::Classic);
        assert_eq!(updated.emoji_skin_tone, EmojiSkinTone::Default);
        assert!(!updated.always_dark_meetings);
        assert_eq!(updated.schema_version, 1);
    }
}

/// Remote mailbox settings never enter the local preferences store.
pub async fn mailbox_absence(
    auth: &crate::auth::AuthService,
    update: Option<crate::domain::absence::AutomaticReplies>,
) -> Result<crate::domain::absence::AutomaticReplies, String> {
    if let Some(settings) = &update {
        settings.validate().map_err(str::to_owned)?;
        if settings.status != "disabled"
            && (absence_message_text(&settings.internal_reply_message)
                .trim()
                .is_empty()
                || (settings.external_audience != "none"
                    && absence_message_text(&settings.external_reply_message)
                        .trim()
                        .is_empty()))
        {
            return Err("settings.absence.messageRequired".into());
        }
    }
    crate::infrastructure::remote::mailbox_absence::exchange(auth, update).await
}

/// Keep Graph's original HTML separately; the editor receives plain text.
pub fn absence_message_text(html: &str) -> String {
    crate::infrastructure::remote::message_content::plain_text_with_inline_emoji(html)
}

pub fn absence_message_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "<br>")
}
