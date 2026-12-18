use super::*;

pub(super) fn locale_from_code(code: &str) -> Locale {
    match code {
        "es" => Locale::Es,
        "en-US" => Locale::EnUs,
        "fr" => Locale::Fr,
        "Sistema" | "system" => Locale::System,
        _ => Locale::PtBr,
    }
}

pub(super) fn preferences_path() -> Option<std::path::PathBuf> {
    let profile = crate::infrastructure::local::instance_profile();
    let app_name = if profile == "default" {
        "Superior Teams".to_owned()
    } else {
        format!("Superior Teams {profile}")
    };
    let app_name = crate::infrastructure::local::instance_tenant()
        .map(|tenant| format!("{app_name} tenant {tenant}"))
        .unwrap_or(app_name);
    directories::ProjectDirs::from("com", "SuperiorTeams", &app_name)
        .map(|directories| directories.config_dir().join("preferences.json"))
}

pub(super) fn load_preferences() -> AppPreferences {
    preferences_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|contents| serde_json::from_str(&contents).ok())
        .unwrap_or_default()
}

pub(super) fn save_preferences(locale: &str, theme: &str, show_chat_previews: bool) {
    let mut preferences = load_preferences();
    preferences.locale = Some(locale.to_owned());
    preferences.theme = Some(theme.to_owned());
    preferences.show_chat_previews = Some(show_chat_previews);
    let mut general = preferences.general_settings.unwrap_or_default();
    general.application_language =
        crate::domain::general_settings::ApplicationLanguage::from_code(locale);
    preferences.general_settings = Some(general.migrate());
    write_preferences(preferences);
}

pub(super) fn save_general_settings(
    settings: &crate::domain::general_settings::GeneralSettings,
    locale: Locale,
) -> Result<(), String> {
    let mut preferences = load_preferences();
    preferences.locale = Some(settings.application_language.code().to_owned());
    preferences.general_settings = Some(settings.clone().migrate());
    write_preferences_checked(preferences, locale)
}

pub(super) fn save_appearance_settings(
    settings: &crate::domain::appearance_settings::AppearanceSettings,
    locale: Locale,
    account_id: &str,
) -> Result<(), String> {
    let mut preferences = load_preferences();
    let settings = settings.clone().migrate();
    if !account_id.trim().is_empty() {
        preferences
            .account_emoji_skin_tones
            .insert(account_id.to_owned(), settings.emoji_skin_tone);
    }
    preferences.theme = Some(settings.theme.code().to_owned());
    preferences.appearance_settings =
        Some(appearance_settings_for_local_snapshot(settings, account_id));
    write_preferences_checked(preferences, locale)
}

pub(super) fn save_device_settings(
    settings: &crate::domain::device_settings::DeviceSettings,
    locale: Locale,
) -> Result<(), String> {
    let mut preferences = load_preferences();
    preferences.device_settings = Some(settings.clone());
    write_preferences_checked(preferences, locale)
}

fn appearance_settings_for_local_snapshot(
    mut settings: crate::domain::appearance_settings::AppearanceSettings,
    account_id: &str,
) -> crate::domain::appearance_settings::AppearanceSettings {
    // Signed-in emoji tone is stored under its account key. Keep it out of the
    // device-wide snapshot so a different account cannot inherit it on boot.
    if !account_id.trim().is_empty() {
        settings.emoji_skin_tone = crate::domain::appearance_settings::EmojiSkinTone::Default;
    }
    settings
}

#[cfg(test)]
mod appearance_preference_scope_tests {
    use super::appearance_settings_for_local_snapshot;
    use crate::domain::appearance_settings::{AppearanceSettings, EmojiSkinTone};

    #[test]
    fn account_scoped_tone_is_removed_from_the_device_snapshot() {
        let settings = AppearanceSettings {
            emoji_skin_tone: EmojiSkinTone::Dark,
            ..AppearanceSettings::default()
        };
        assert_eq!(
            appearance_settings_for_local_snapshot(settings, "tenant-a/account-a").emoji_skin_tone,
            EmojiSkinTone::Default
        );
    }

    #[test]
    fn unauthenticated_tone_remains_available_for_first_account_migration() {
        let settings = AppearanceSettings {
            emoji_skin_tone: EmojiSkinTone::Light,
            ..AppearanceSettings::default()
        };
        assert_eq!(
            appearance_settings_for_local_snapshot(settings, "").emoji_skin_tone,
            EmojiSkinTone::Light
        );
    }
}

pub(super) fn save_account_emoji_skin_tone(
    account_id: &str,
    tone: crate::domain::appearance_settings::EmojiSkinTone,
    locale: Locale,
) -> Result<(), String> {
    if account_id.trim().is_empty() {
        return Ok(());
    }
    let mut preferences = load_preferences();
    preferences
        .account_emoji_skin_tones
        .insert(account_id.to_owned(), tone);
    write_preferences_checked(preferences, locale)
}

#[cfg(target_os = "linux")]
pub(super) fn save_native_titlebar_preference(enabled: bool) {
    let mut preferences = load_preferences();
    preferences.use_native_titlebar = Some(enabled);
    write_preferences(preferences);
}

pub(super) fn save_chat_list_width(width: f32) {
    let mut preferences = load_preferences();
    preferences.chat_list_width = Some(width.clamp(280.0, 500.0));
    write_preferences(preferences);
}

pub(super) fn save_chat_list_section_visibility(show_muted_chats: bool, show_meeting_chats: bool) {
    let mut preferences = load_preferences();
    preferences.show_muted_chats = Some(show_muted_chats);
    preferences.show_meeting_chats = Some(show_meeting_chats);
    write_preferences(preferences);
}

pub(super) fn save_hidden_team_ids(hidden_team_ids: HashSet<String>) {
    let mut preferences = load_preferences();
    let mut hidden_team_ids = hidden_team_ids.into_iter().collect::<Vec<_>>();
    hidden_team_ids.sort_unstable();
    preferences.hidden_team_ids = hidden_team_ids;
    write_preferences(preferences);
}

pub(super) fn save_reaction_recent(reaction: &str) {
    let mut preferences = load_preferences();
    preferences
        .reaction_recent_emojis
        .retain(|item| item != reaction);
    preferences
        .reaction_recent_emojis
        .insert(0, reaction.to_owned());
    preferences.reaction_recent_emojis.truncate(48);
    write_preferences(preferences);
}

impl AppRoot {
    pub(super) fn sync_chat_list_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = width.clamp(280.0, 500.0);
        self.chat
            .update(cx, |view, cx| view.set_chat_list_width(width, cx));
        self.teams
            .update(cx, |view, cx| view.set_sidebar_width(width, cx));
        save_chat_list_width(width);
    }
}

pub(super) fn save_meeting_media_preferences(camera_enabled: bool, microphone_enabled: bool) {
    let mut preferences = load_preferences();
    preferences.meeting_camera_enabled = Some(camera_enabled);
    preferences.meeting_microphone_enabled = Some(microphone_enabled);
    write_preferences(preferences);
}

pub(super) fn calendar_view_from_choice(choice: &str) -> CalendarViewKind {
    if let Some(count) = choice
        .strip_prefix("days:")
        .and_then(|value| value.parse::<u8>().ok())
        .filter(|count| (2..=7).contains(count))
    {
        return CalendarViewKind::Days(count);
    }
    match choice {
        "Mês" | "month" => CalendarViewKind::Month,
        "Dia" | "day" => CalendarViewKind::Day,
        "Semana de trabalho" | "workweek" => CalendarViewKind::WorkWeek,
        "Agenda" | "agenda" => CalendarViewKind::Agenda,
        "Semana" | "week" => CalendarViewKind::Week,
        _ => CalendarViewKind::Week,
    }
}

pub(super) fn calendar_view_choice(view: CalendarViewKind) -> String {
    match view {
        CalendarViewKind::Month => "month".into(),
        CalendarViewKind::Week => "week".into(),
        CalendarViewKind::WorkWeek => "workweek".into(),
        CalendarViewKind::Day => "day".into(),
        CalendarViewKind::Days(count) => format!("days:{}", count.clamp(1, 7)),
        CalendarViewKind::Agenda => "agenda".into(),
    }
}

pub(super) fn save_calendar_view(view: CalendarViewKind) {
    let mut preferences = load_preferences();
    preferences.calendar_view = Some(calendar_view_choice(view));
    write_preferences(preferences);
}

pub(super) fn save_window_preferences(bounds: Bounds<gpui::Pixels>, maximized: bool) {
    save_window_preferences_values(
        (bounds.origin.x / px(1.)).round() as i32,
        (bounds.origin.y / px(1.)).round() as i32,
        (bounds.size.width / px(1.)).round() as i32,
        (bounds.size.height / px(1.)).round() as i32,
        maximized,
    );
}

pub(super) fn save_window_preferences_values(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    maximized: bool,
) {
    let mut preferences = load_preferences();
    preferences.window_geometry_saved = Some(true);
    preferences.window_maximized = Some(maximized);
    if !maximized {
        preferences.window_x = Some(x);
        preferences.window_y = Some(y);
        preferences.window_width = Some(width);
        preferences.window_height = Some(height);
    }
    write_preferences(preferences);
}

pub(super) fn write_preferences(preferences: AppPreferences) {
    let locale = preferences
        .locale
        .as_deref()
        .map(locale_from_code)
        .unwrap_or(Locale::System);
    let _ = write_preferences_checked(preferences, locale);
}

fn write_preferences_checked(preferences: AppPreferences, locale: Locale) -> Result<(), String> {
    let Some(path) = preferences_path() else {
        return Err(tr(
            locale,
            "settings.errors.preferencesPathUnavailable",
            "O diretório de preferências não está disponível.",
        )
        .to_string());
    };
    let Some(parent) = path.parent() else {
        return Err(tr(
            locale,
            "settings.errors.preferencesParentUnavailable",
            "O caminho de preferências não possui diretório pai.",
        )
        .to_string());
    };
    std::fs::create_dir_all(parent).map_err(|error| {
        let detail = error.to_string();
        tr_args(
            locale,
            "settings.errors.createPreferencesDirectory",
            "Não foi possível criar o diretório de preferências: {error}",
            [("error", detail.as_str())],
        )
        .to_string()
    })?;
    let contents = serde_json::to_vec_pretty(&preferences).map_err(|error| {
        let detail = error.to_string();
        tr_args(
            locale,
            "settings.errors.serializePreferences",
            "Não foi possível serializar as preferências: {error}",
            [("error", detail.as_str())],
        )
        .to_string()
    })?;
    std::fs::write(path, contents).map_err(|error| {
        let detail = error.to_string();
        tr_args(
            locale,
            "settings.errors.writePreferences",
            "Não foi possível gravar as preferências: {error}",
            [("error", detail.as_str())],
        )
        .to_string()
    })
}

pub(super) fn main_window_bounds(preferences: &AppPreferences, cx: &gpui::App) -> WindowBounds {
    if preferences.window_geometry_saved.unwrap_or(false) {
        let width = preferences.window_width.unwrap_or(1440).max(960) as f32;
        let height = preferences.window_height.unwrap_or(900).max(640) as f32;
        let restored = Bounds::new(
            point(
                px(preferences.window_x.unwrap_or(0) as f32),
                px(preferences.window_y.unwrap_or(0) as f32),
            ),
            size(px(width), px(height)),
        );
        if preferences.window_maximized.unwrap_or(false) {
            WindowBounds::Maximized(restored)
        } else {
            WindowBounds::Windowed(restored)
        }
    } else {
        WindowBounds::Windowed(Bounds::centered(None, size(px(1440.), px(900.)), cx))
    }
}
