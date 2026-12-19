use std::sync::OnceLock;

use gpui::SharedString;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    PtBr,
    Es,
    EnUs,
    Fr,
    System,
}

impl Locale {
    pub const fn code(self) -> &'static str {
        match self {
            Self::PtBr => "pt-BR",
            Self::Es => "es",
            Self::EnUs => "en-US",
            Self::Fr => "fr",
            Self::System => "pt-BR",
        }
    }

    pub fn from_system() -> Self {
        for language in sys_locale::get_locales() {
            let language = language.to_ascii_lowercase();
            if language == "es" || language.starts_with("es-") {
                return Self::Es;
            }
            if language == "fr" || language.starts_with("fr-") {
                return Self::Fr;
            }
            if language == "en" || language.starts_with("en-") {
                return Self::EnUs;
            }
            if language == "pt" || language.starts_with("pt-") {
                return Self::PtBr;
            }
        }
        Self::PtBr
    }

    pub(crate) fn resolved(self) -> Self {
        match self {
            Self::System => Self::from_system(),
            locale => locale,
        }
    }
}

fn catalogs() -> &'static serde_json::Value {
    static CATALOGS: OnceLock<serde_json::Value> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/i18n/catalogs.json"))
            .expect("the copied Qt message catalog must be valid JSON")
    })
}

pub fn tr(locale: Locale, key: &str, fallback: &str) -> SharedString {
    let catalogs = catalogs();
    let locale = locale.resolved().code();
    catalogs
        .get(locale)
        .and_then(|messages| messages.get(key))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            catalogs
                .get("en-US")
                .and_then(|messages| messages.get(key))
                .and_then(serde_json::Value::as_str)
        })
        .or_else(|| {
            catalogs
                .get("pt-BR")
                .and_then(|messages| messages.get(key))
                .and_then(serde_json::Value::as_str)
        })
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.to_owned())
        .into()
}

pub fn tr_static(locale: Locale, key: &str, fallback: &'static str) -> &'static str {
    let catalogs = catalogs();
    let locale = locale.resolved().code();
    catalogs
        .get(locale)
        .and_then(|messages| messages.get(key))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            catalogs
                .get("en-US")
                .and_then(|messages| messages.get(key))
                .and_then(serde_json::Value::as_str)
        })
        .or_else(|| {
            catalogs
                .get("pt-BR")
                .and_then(|messages| messages.get(key))
                .and_then(serde_json::Value::as_str)
        })
        .unwrap_or(fallback)
}

pub fn calendar_weekday(locale: Locale, sunday_index: usize, abbreviated: bool) -> &'static str {
    let (full, short) = match sunday_index % 7 {
        0 => ("Sunday", "Sun"),
        1 => ("Monday", "Mon"),
        2 => ("Tuesday", "Tue"),
        3 => ("Wednesday", "Wed"),
        4 => ("Thursday", "Thu"),
        5 => ("Friday", "Fri"),
        _ => ("Saturday", "Sat"),
    };
    let key = if abbreviated {
        match sunday_index % 7 {
            0 => "calendar.date.weekday.short.sunday",
            1 => "calendar.date.weekday.short.monday",
            2 => "calendar.date.weekday.short.tuesday",
            3 => "calendar.date.weekday.short.wednesday",
            4 => "calendar.date.weekday.short.thursday",
            5 => "calendar.date.weekday.short.friday",
            _ => "calendar.date.weekday.short.saturday",
        }
    } else {
        match sunday_index % 7 {
            0 => "calendar.date.weekday.long.sunday",
            1 => "calendar.date.weekday.long.monday",
            2 => "calendar.date.weekday.long.tuesday",
            3 => "calendar.date.weekday.long.wednesday",
            4 => "calendar.date.weekday.long.thursday",
            5 => "calendar.date.weekday.long.friday",
            _ => "calendar.date.weekday.long.saturday",
        }
    };
    tr_static(locale, key, if abbreviated { short } else { full })
}

pub fn calendar_weekday_header(locale: Locale, sunday_index: usize) -> &'static str {
    let (key, fallback) = match sunday_index % 7 {
        0 => ("calendar.date.weekday.header.sunday", "SUN"),
        1 => ("calendar.date.weekday.header.monday", "MON"),
        2 => ("calendar.date.weekday.header.tuesday", "TUE"),
        3 => ("calendar.date.weekday.header.wednesday", "WED"),
        4 => ("calendar.date.weekday.header.thursday", "THU"),
        5 => ("calendar.date.weekday.header.friday", "FRI"),
        _ => ("calendar.date.weekday.header.saturday", "SAT"),
    };
    tr_static(locale, key, fallback)
}

pub fn calendar_month(locale: Locale, one_based_month: u32, abbreviated: bool) -> &'static str {
    let (full, short) = match one_based_month.saturating_sub(1).min(11) {
        0 => ("January", "Jan"),
        1 => ("February", "Feb"),
        2 => ("March", "Mar"),
        3 => ("April", "Apr"),
        4 => ("May", "May"),
        5 => ("June", "Jun"),
        6 => ("July", "Jul"),
        7 => ("August", "Aug"),
        8 => ("September", "Sep"),
        9 => ("October", "Oct"),
        10 => ("November", "Nov"),
        _ => ("December", "Dec"),
    };
    let key = if abbreviated {
        match one_based_month.saturating_sub(1).min(11) {
            0 => "calendar.date.month.short.january",
            1 => "calendar.date.month.short.february",
            2 => "calendar.date.month.short.march",
            3 => "calendar.date.month.short.april",
            4 => "calendar.date.month.short.may",
            5 => "calendar.date.month.short.june",
            6 => "calendar.date.month.short.july",
            7 => "calendar.date.month.short.august",
            8 => "calendar.date.month.short.september",
            9 => "calendar.date.month.short.october",
            10 => "calendar.date.month.short.november",
            _ => "calendar.date.month.short.december",
        }
    } else {
        match one_based_month.saturating_sub(1).min(11) {
            0 => "calendar.date.month.long.january",
            1 => "calendar.date.month.long.february",
            2 => "calendar.date.month.long.march",
            3 => "calendar.date.month.long.april",
            4 => "calendar.date.month.long.may",
            5 => "calendar.date.month.long.june",
            6 => "calendar.date.month.long.july",
            7 => "calendar.date.month.long.august",
            8 => "calendar.date.month.long.september",
            9 => "calendar.date.month.long.october",
            10 => "calendar.date.month.long.november",
            _ => "calendar.date.month.long.december",
        }
    };
    tr_static(locale, key, if abbreviated { short } else { full })
}

pub fn tr_args<'a>(
    locale: Locale,
    key: &str,
    fallback: &str,
    arguments: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> SharedString {
    let mut message = tr(locale, key, fallback).to_string();
    for (name, value) in arguments {
        message = message.replace(&format!("{{{name}}}"), value);
    }
    message.into()
}

/// Resolve backend issue payloads and text markers before rendering them.
/// Markers may include a plural count, for example `key|count=2`.
pub fn localize_backend_text(locale: Locale, value: &str) -> String {
    if let Some(issue) = localize_issue_payload(locale, value) {
        return issue;
    }

    let mut result = String::with_capacity(value.len());
    let mut remaining = value;
    while let Some(start) = remaining.find("⟪i18n:") {
        result.push_str(&remaining[..start]);
        let descriptor_start = start + "⟪i18n:".len();
        let Some(end) = remaining[descriptor_start..].find('⟫') else {
            result.push_str(&remaining[start..]);
            return result;
        };
        let token = &remaining[start..descriptor_start + end + '⟫'.len_utf8()];
        let descriptor = &remaining[descriptor_start..descriptor_start + end];
        let mut fields = descriptor.split('|');
        let key = fields.next().unwrap_or_default();
        let mut translated = tr(locale, key, token).to_string();
        if let Some(count) = fields
            .find_map(|field| field.strip_prefix("count="))
            .and_then(|count| count.parse::<i64>().ok())
        {
            translated = localize_plural(&translated, count);
        }
        result.push_str(&translated);
        remaining = &remaining[descriptor_start + end + '⟫'.len_utf8()..];
    }
    result.push_str(remaining);
    result
}

fn localize_issue_payload(locale: Locale, value: &str) -> Option<String> {
    let payload = serde_json::from_str::<serde_json::Value>(value).ok()?;
    let object = payload.as_object()?;
    if object.is_empty()
        || object.keys().any(|key| key != "key" && key != "retryable")
        || object
            .get("retryable")
            .is_some_and(|retryable| !retryable.is_boolean())
    {
        return None;
    }

    let key = object.get("key")?.as_str()?;
    if !key.starts_with("errors.") && !key.starts_with("startup.errors.") {
        return None;
    }

    let fallback = tr(
        locale,
        "errors.generic",
        "Não foi possível concluir esta ação.",
    )
    .to_string();
    Some(tr(locale, key, &fallback).to_string())
}

fn localize_plural(value: &str, count: i64) -> String {
    let prefix = "{count, plural, one {";
    let Some(start) = value.find(prefix) else {
        return value.to_owned();
    };
    let one_start = start + prefix.len();
    let Some(other_marker) = value[one_start..].find("} other {") else {
        return value.to_owned();
    };
    let one_end = one_start + other_marker;
    let other_start = one_end + "} other {".len();
    let Some(other_end_rel) = value[other_start..].find("}}") else {
        return value.to_owned();
    };
    let other_end = other_start + other_end_rel;
    let selected = if count == 1 {
        &value[one_start..one_end]
    } else {
        &value[other_start..other_end]
    }
    .replace('#', &count.to_string());
    let mut result = value.to_owned();
    result.replace_range(start..other_end + 2, &selected);
    result
}

#[cfg(test)]
mod tests {
    use super::{Locale, tr};

    #[test]
    fn devices_settings_keys_are_translated_across_all_locales() {
        let keys = [
            "settings.devices.title",
            "settings.devices.refresh",
            "settings.devices.audio",
            "settings.devices.audioHelp",
            "settings.devices.speaker",
            "settings.devices.microphone",
            "settings.devices.systemDefault",
            "settings.devices.defaultTag",
            "settings.devices.nextCall",
            "settings.devices.cameraNextCall",
            "settings.devices.automaticGain",
            "settings.devices.agcHelp",
            "settings.devices.noiseSuppression",
            "settings.devices.noiseHelp",
            "settings.devices.hid",
            "settings.devices.hidHelp",
            "settings.devices.voiceIsolation",
            "settings.devices.voiceIsolationHelp",
            "settings.devices.spatialAudio",
            "settings.devices.spatialAudioHelp",
            "settings.devices.secondaryRinger",
            "settings.devices.secondaryRingerHelp",
            "settings.devices.testAudioTitle",
            "settings.devices.testAudioHelp",
            "settings.devices.testCall",
            "settings.devices.localTest",
            "settings.devices.testCallHelp",
            "settings.devices.diagnosticsTitle",
            "settings.devices.diagnosticsHelp",
            "settings.devices.saveCallReports",
            "settings.devices.saveCallReportsHelp",
            "settings.devices.openCallReports",
            "settings.devices.video",
            "settings.devices.videoHelp",
            "settings.devices.camera",
            "settings.devices.previewPlaceholder",
            "settings.devices.startPreview",
            "settings.devices.stopPreview",
            "settings.devices.previewStarting",
            "settings.devices.previewPermissionDenied",
            "settings.devices.previewUnavailable",
            "settings.devices.previewBusy",
            "settings.devices.previewFailed",
            "settings.devices.previewRetry",
            "settings.devices.mirror",
            "settings.devices.mirrorHelp",
            "settings.devices.brightness",
            "settings.devices.brightnessHelp",
            "settings.devices.softFocus",
            "settings.devices.softFocusHelp",
            "settings.devices.greenScreen",
            "settings.devices.greenScreenHelp",
            "settings.devices.superResolution",
            "settings.devices.superResolutionHelp",
            "settings.devices.connectedDevices",
            "settings.devices.connectedDevicesHelp",
            "settings.devices.meetingRoomMode",
            "settings.devices.meetingRoomHelp",
        ];

        for locale in [Locale::PtBr, Locale::EnUs, Locale::Es, Locale::Fr] {
            for key in keys {
                let translated = tr(locale, key, "__MISSING__");
                assert_ne!(
                    translated.as_ref(),
                    "__MISSING__",
                    "missing translation for {key} in {locale:?}"
                );
                assert_ne!(
                    translated.as_ref(),
                    key,
                    "raw key exposed for {key} in {locale:?}"
                );
                assert!(
                    !translated.trim().is_empty(),
                    "empty translation for {key} in {locale:?}"
                );
            }
        }
    }
}
