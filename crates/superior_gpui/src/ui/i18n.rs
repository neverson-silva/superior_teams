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
