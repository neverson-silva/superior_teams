use super::*;

pub(super) fn non_empty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

pub(super) fn parse_rows(json: &str) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(json).unwrap_or_default()
}

pub(super) fn string(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn value_string(row: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| row.get(*key).and_then(Value::as_str).unwrap_or_default())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn format_backend_issue(locale: Locale, detail: &str) -> String {
    if detail.trim().is_empty() {
        return String::new();
    }
    let Ok(issue) = serde_json::from_str::<Value>(detail) else {
        return tr(
            locale,
            "errors.generic",
            "Não foi possível concluir esta ação.",
        )
        .to_string();
    };
    let Some(key) = issue.get("key").and_then(Value::as_str) else {
        return tr(
            locale,
            "errors.generic",
            "Não foi possível concluir esta ação.",
        )
        .to_string();
    };
    let generic = tr(
        locale,
        "errors.generic",
        "Não foi possível concluir esta ação.",
    );
    let localized = tr(locale, key, "").to_string();
    let mut message = if localized.is_empty() {
        generic.to_string()
    } else {
        localized
    };
    if let Some(parameters) = issue.get("params").and_then(Value::as_object) {
        for (name, value) in parameters {
            let replacement = js_string_value(value);
            message = message.replace(&format!("{{{name}}}"), &replacement);
        }
    }
    message
}

pub(super) fn backend_issue_has_key(detail: &str, key: &str) -> bool {
    serde_json::from_str::<Value>(detail)
        .ok()
        .is_some_and(|issue| issue.get("key").and_then(Value::as_str) == Some(key))
}

pub(super) fn js_string_value(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                _ => js_string_value(value),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}
