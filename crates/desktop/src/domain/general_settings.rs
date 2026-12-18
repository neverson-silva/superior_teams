//! Typed, versioned preferences for the General settings page.
//!
//! These values describe local client behavior. Mailbox and Teams service
//! settings deliberately live behind separate capability-aware integrations.

use serde::{Deserialize, Serialize};

pub const GENERAL_SETTINGS_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplicationLanguage {
    #[default]
    System,
    PortugueseBrazil,
    Spanish,
    EnglishUnitedStates,
    French,
}

impl ApplicationLanguage {
    pub fn from_code(code: &str) -> Self {
        match code {
            "pt-BR" => Self::PortugueseBrazil,
            "es" => Self::Spanish,
            "en-US" => Self::EnglishUnitedStates,
            "fr" => Self::French,
            _ => Self::System,
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::System => "Sistema",
            Self::PortugueseBrazil => "pt-BR",
            Self::Spanish => "es",
            Self::EnglishUnitedStates => "en-US",
            Self::French => "fr",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowOpenBehavior {
    #[default]
    MainWindow,
    NewWindow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionalFormat {
    #[default]
    System,
    DayMonthYear,
    MonthDayYear,
    YearMonthDay,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockFormat {
    #[default]
    System,
    TwentyFourHour,
    TwelveHour,
}

/// Persisted client settings. `#[serde(default)]` makes older preferences
/// files migrate without a one-off database or a startup rewrite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralSettings {
    pub schema_version: u16,
    pub start_on_login: bool,
    pub start_in_background: bool,
    pub application_language: ApplicationLanguage,
    pub follow_system_region: bool,
    pub regional_format: RegionalFormat,
    pub clock_format: ClockFormat,
    pub content_open_behavior: WindowOpenBehavior,
    pub new_chat_open_behavior: WindowOpenBehavior,
    pub confirm_leave_meeting: bool,
    /// The shell already installs the tray/menu bar integration by default.
    pub show_menu_bar_extension: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            schema_version: GENERAL_SETTINGS_SCHEMA_VERSION,
            start_on_login: false,
            start_in_background: false,
            application_language: ApplicationLanguage::System,
            follow_system_region: true,
            regional_format: RegionalFormat::System,
            clock_format: ClockFormat::System,
            content_open_behavior: WindowOpenBehavior::MainWindow,
            new_chat_open_behavior: WindowOpenBehavior::MainWindow,
            confirm_leave_meeting: false,
            show_menu_bar_extension: true,
        }
    }
}

impl GeneralSettings {
    pub fn migrate(mut self) -> Self {
        // Versions before this typed model had no schema marker. Unknown newer
        // values safely fall back to the current defaults field by field via
        // serde and are rewritten as the current version on the next change.
        self.schema_version = GENERAL_SETTINGS_SCHEMA_VERSION;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneralSettingsChange {
    StartOnLogin(bool),
    StartInBackground(bool),
    ConfirmLeaveMeeting(bool),
    ShowMenuBarExtension(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSettingsTarget {
    LanguageAndRegion,
    DateAndTime,
    LoginItems,
    Notifications,
}
