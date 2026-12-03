use crate::errors::{Result, RpcError};
use crate::types::{AiSettings, Settings, Shortcuts};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub const DEFAULT_BASE_URL: &str = "http://localhost:11434";

pub fn default_settings() -> Settings {
    Settings {
        shortcuts: Shortcuts { capture: "Control+Alt+N".into(), search: "Control+Alt+F".into() },
        launch_at_login: false,
        ai: AiSettings {
            enabled: false,
            base_url: DEFAULT_BASE_URL.into(),
            chat_model: String::new(),
            embed_model: String::new(),
        },
    }
}

fn str_or(v: Option<&Value>, fallback: &str) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => fallback.to_string(),
    }
}

fn bool_or(v: Option<&Value>, fallback: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        _ => fallback,
    }
}

/// 저장해 둔 설정(JSON)에 빠진 값을 기본값으로 채운다.
pub fn merge_settings(stored: &Value) -> Settings {
    let d = default_settings();
    let sc = stored.get("shortcuts");
    let ai = stored.get("ai");
    Settings {
        shortcuts: Shortcuts {
            capture: str_or(sc.and_then(|s| s.get("capture")), &d.shortcuts.capture),
            search: str_or(sc.and_then(|s| s.get("search")), &d.shortcuts.search),
        },
        launch_at_login: bool_or(stored.get("launchAtLogin"), d.launch_at_login),
        ai: AiSettings {
            enabled: bool_or(ai.and_then(|a| a.get("enabled")), d.ai.enabled),
            base_url: str_or(ai.and_then(|a| a.get("baseUrl")), &d.ai.base_url),
            chat_model: str_or(ai.and_then(|a| a.get("chatModel")), &d.ai.chat_model),
            embed_model: str_or(ai.and_then(|a| a.get("embedModel")), &d.ai.embed_model),
        },
    }
}

/// "mac-studio:11434" 처럼 적어도 http:// 를 붙이고 끝 / 를 뗀다.
pub fn normalize_base_url(raw: &str) -> Result<String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return Ok(DEFAULT_BASE_URL.into());
    }
    let lower = s.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        s = format!("http://{s}");
    }
    let url = url::Url::parse(&s).map_err(|_| RpcError::invalid(format!("Ollama 주소를 읽을 수 없습니다: {raw}")))?;
    Ok(url.as_str().trim_end_matches('/').to_string())
}

static ACCELERATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:(?:Command|Cmd|Control|Ctrl|CommandOrControl|CmdOrCtrl|Alt|Option|AltGr|Shift|Super|Meta)\+)+[^+\s]+$|^F(?:[1-9]|1\d|2[0-4])$",
    )
    .unwrap()
});

/// JavaScript `String(v ?? '')`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// JavaScript `Boolean(v)`.
fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// 바꿀 값만 담은 patch 를 현재 설정에 덮고 검증한다.
pub fn apply_patch(current: &Settings, patch: &Value) -> Result<Settings> {
    let mut next = current.clone();
    if let Some(sc) = patch.get("shortcuts").and_then(Value::as_object) {
        if let Some(v) = sc.get("capture") {
            next.shortcuts.capture = js_string(v);
        }
        if let Some(v) = sc.get("search") {
            next.shortcuts.search = js_string(v);
        }
    }
    if let Some(v) = patch.get("launchAtLogin").filter(|v| !v.is_null()) {
        next.launch_at_login = js_truthy(v);
    }
    if let Some(ai) = patch.get("ai").and_then(Value::as_object) {
        if let Some(v) = ai.get("enabled") {
            next.ai.enabled = js_truthy(v);
        }
        if let Some(v) = ai.get("baseUrl") {
            next.ai.base_url = js_string(v);
        }
        if let Some(v) = ai.get("chatModel") {
            next.ai.chat_model = js_string(v);
        }
        if let Some(v) = ai.get("embedModel") {
            next.ai.embed_model = js_string(v);
        }
    }
    for acc in [&mut next.shortcuts.capture, &mut next.shortcuts.search] {
        let trimmed = acc.trim().to_string();
        if !ACCELERATOR.is_match(&trimmed) {
            let shown = if trimmed.is_empty() { "(비어 있음)" } else { &trimmed };
            return Err(RpcError::invalid(format!("단축키 형식이 올바르지 않습니다: {shown}")));
        }
        *acc = trimmed;
    }
    if next.shortcuts.capture.to_lowercase() == next.shortcuts.search.to_lowercase() {
        return Err(RpcError::invalid("새 메모와 검색에 같은 단축키를 쓸 수 없습니다."));
    }
    next.ai.base_url = normalize_base_url(&next.ai.base_url)?;
    next.ai.chat_model = next.ai.chat_model.trim().to_string();
    next.ai.embed_model = next.ai.embed_model.trim().to_string();
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn base_url() {
        assert_eq!(normalize_base_url("mac-studio.local:11434/").unwrap(), "http://mac-studio.local:11434");
        assert_eq!(normalize_base_url("").unwrap(), DEFAULT_BASE_URL);
        assert_eq!(normalize_base_url("HTTPS://Studio.test/").unwrap(), "https://studio.test");
        assert!(normalize_base_url("http://").is_err());
    }

    #[test]
    fn merges_partial_settings() {
        let s = merge_settings(&json!({"ai": {"enabled": true}}));
        assert!(s.ai.enabled);
        assert_eq!(s.ai.base_url, DEFAULT_BASE_URL);
        assert_eq!(s.shortcuts.capture, "Control+Alt+N");
        assert_eq!(merge_settings(&Value::Null), default_settings());
    }

    #[test]
    fn validates_shortcuts() {
        let d = default_settings();
        assert!(apply_patch(&d, &json!({"shortcuts": {"capture": "N"}})).is_err());
        assert!(apply_patch(&d, &json!({"shortcuts": {"capture": "Control+Alt+F"}})).is_err());
        assert_eq!(apply_patch(&d, &json!({"shortcuts": {"capture": " F5 "}})).unwrap().shortcuts.capture, "F5");
        assert_eq!(
            apply_patch(&d, &json!({"shortcuts": {"capture": "Control+Shift+M"}})).unwrap().shortcuts.capture,
            "Control+Shift+M"
        );
    }
}
