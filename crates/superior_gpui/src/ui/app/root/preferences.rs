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

pub(super) fn theme_from_choice(choice: &str) -> ThemeVariant {
    match choice {
        "light" => ThemeVariant::Light,
        "classic" => ThemeVariant::Classic,
        "highContrast" => ThemeVariant::HighContrast,
        "system" => ThemeVariant::System,
        _ => ThemeVariant::Dark,
    }
}

pub(super) fn theme_choice(variant: ThemeVariant) -> &'static str {
    match variant {
        ThemeVariant::Dark => "dark",
        ThemeVariant::Light => "light",
        ThemeVariant::Classic => "classic",
        ThemeVariant::HighContrast => "highContrast",
        ThemeVariant::System => "system",
    }
}

pub(super) fn preferences_path() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("com", "SuperiorTeams", "Superior Teams")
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
    write_preferences(preferences);
}

pub(super) fn save_chat_list_width(width: f32) {
    let mut preferences = load_preferences();
    preferences.chat_list_width = Some(width.clamp(280.0, 500.0));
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
    match choice {
        "Mês" | "month" => CalendarViewKind::Month,
        "Dia" | "day" => CalendarViewKind::Day,
        "Semana de trabalho" | "workweek" => CalendarViewKind::WorkWeek,
        "Agenda" | "agenda" => CalendarViewKind::Agenda,
        _ => CalendarViewKind::Week,
    }
}

pub(super) fn calendar_view_choice(view: CalendarViewKind) -> &'static str {
    match view {
        CalendarViewKind::Month => "Mês",
        CalendarViewKind::Week => "Semana",
        CalendarViewKind::WorkWeek => "Semana de trabalho",
        CalendarViewKind::Day => "Dia",
        CalendarViewKind::Agenda => "Agenda",
    }
}

pub(super) fn save_calendar_view(view: CalendarViewKind) {
    let mut preferences = load_preferences();
    preferences.calendar_view = Some(calendar_view_choice(view).to_owned());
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
    let Some(path) = preferences_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    if let Ok(contents) = serde_json::to_vec_pretty(&preferences) {
        let _ = std::fs::write(path, contents);
    }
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
