use std::{
    path::{Path, PathBuf},
    sync::RwLock,
};

use serde::{Deserialize, Serialize};

const DEFAULT_LOCALE: &str = "pt-BR";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalePreference {
    pub mode: String,
    pub locale: String,
    pub initialized: bool,
}

pub struct LocaleSettings {
    preference: RwLock<LocalePreference>,
    path: PathBuf,
}

impl LocaleSettings {
    pub fn open(path: PathBuf) -> Self {
        let preference = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<LocalePreference>(&bytes).ok())
            .filter(|preference| valid_preference(&preference.mode, &preference.locale))
            .unwrap_or_else(|| LocalePreference {
                mode: "system".into(),
                locale: system_locale(),
                initialized: false,
            });
        Self {
            preference: RwLock::new(preference),
            path,
        }
    }

    pub fn get(&self) -> LocalePreference {
        let mut preference = self
            .preference
            .read()
            .map(|preference| preference.clone())
            .unwrap_or(LocalePreference {
                mode: "system".into(),
                locale: DEFAULT_LOCALE.into(),
                initialized: false,
            });
        if preference.mode == "system" {
            preference.locale = system_locale();
        }
        preference
    }

    pub fn set(&self, mode: &str, locale: &str) -> Result<LocalePreference, String> {
        let locale = normalize_locale(locale).ok_or_else(|| "locale_unsupported".to_string())?;
        if mode != "system" && mode != "manual" {
            return Err("locale_preference_invalid".into());
        }
        let preference = LocalePreference {
            mode: mode.into(),
            locale: if mode == "system" {
                system_locale()
            } else {
                locale
            },
            initialized: true,
        };
        let mut current = self
            .preference
            .write()
            .map_err(|_| "locale_state_unavailable")?;
        let bytes = serde_json::to_vec(&preference).map_err(|_| "locale_persist_failed")?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| "locale_persist_failed")?;
        }
        persist_preference(&self.path, &bytes).map_err(|_| "locale_persist_failed")?;

        *current = preference.clone();
        Ok(preference)
    }
}

fn valid_preference(mode: &str, locale: &str) -> bool {
    (mode == "system" || mode == "manual") && normalize_locale(locale).is_some()
}

fn normalize_locale(value: &str) -> Option<String> {
    let normalized = value.trim().replace('_', "-").to_ascii_lowercase();
    if normalized == "pt" || normalized.starts_with("pt-") {
        Some("pt-BR".into())
    } else if normalized == "es" || normalized.starts_with("es-") {
        Some("es".into())
    } else if normalized == "en" || normalized.starts_with("en-") {
        Some("en-US".into())
    } else if normalized == "fr" || normalized.starts_with("fr-") {
        Some("fr".into())
    } else {
        None
    }
}

fn system_locale() -> String {
    sys_locale::get_locale()
        .and_then(|locale| normalize_locale(&locale))
        .unwrap_or_else(|| DEFAULT_LOCALE.into())
}

fn persist_preference(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, bytes)?;
    #[cfg(windows)]
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_supported_language_families_and_region_variants() {
        assert_eq!(normalize_locale("pt_PT.UTF-8"), Some("pt-BR".into()));
        assert_eq!(normalize_locale("es-MX"), Some("es".into()));
        assert_eq!(normalize_locale("en-GB"), Some("en-US".into()));
        assert_eq!(normalize_locale("fr-CA"), Some("fr".into()));
        assert_eq!(normalize_locale("de-DE"), None);
    }

    #[test]
    fn reads_preference_and_recovers_from_corrupt_storage() {
        let path = std::env::temp_dir().join(format!(
            "superior-teams-locale-{}.json",
            uuid::Uuid::new_v4()
        ));
        let settings = LocaleSettings::open(path.clone());
        assert_eq!(settings.get().mode, "system");
        assert!(!settings.get().initialized);

        let selected = settings.set("manual", "fr-CA").unwrap();
        assert_eq!(selected.locale, "fr");
        assert_eq!(LocaleSettings::open(path.clone()).get().locale, "fr");

        std::fs::write(&path, b"not json").unwrap();
        let recovered = LocaleSettings::open(path.clone()).get();
        assert_eq!(recovered.mode, "system");
        assert!(!recovered.initialized);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn system_preference_does_not_pin_the_locale_passed_by_the_frontend() {
        let path = std::env::temp_dir().join(format!(
            "superior-teams-locale-{}.json",
            uuid::Uuid::new_v4()
        ));
        let settings = LocaleSettings::open(path.clone());
        let system = settings.set("system", "fr").unwrap();
        assert_eq!(system.locale, system_locale());
        assert_eq!(settings.get().locale, system_locale());
        let _ = std::fs::remove_file(path);
    }
}
