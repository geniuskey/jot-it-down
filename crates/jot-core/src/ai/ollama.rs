use super::http::{Http, HttpError};
use crate::types::OllamaModel;
use futures_util::future::join_all;
use regex::Regex;
use serde_json::{json, Value};
use std::fmt;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OllamaErrorKind {
    Connection,
    Timeout,
    Model,
    Http,
    Parse,
}

#[derive(Debug, Clone)]
pub struct OllamaError {
    pub kind: OllamaErrorKind,
    pub message: String,
}

impl OllamaError {
    pub fn new(kind: OllamaErrorKind, message: impl Into<String>) -> Self {
        OllamaError { kind, message: message.into() }
    }
}

impl fmt::Display for OllamaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OllamaError {}

/// Ollama HTTP API 의 얇은 클라이언트. 메모 데이터는 사용자가 설정한 base_url 로만 보낸다.
pub struct OllamaClient {
    pub base_url: String,
    http: Arc<dyn Http>,
}

static EMBED_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)embed|bge|e5-|minilm|gte-").unwrap());
static BERT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)bert").unwrap());
static THINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)think").unwrap());

impl OllamaClient {
    pub fn new(base_url: &str, http: Arc<dyn Http>) -> Self {
        OllamaClient { base_url: base_url.trim_end_matches('/').to_string(), http }
    }

    async fn request(&self, path: &str, body: Option<Value>, timeout_ms: u64) -> Result<Value, OllamaError> {
        let res = self
            .http
            .request(format!("{}{}", self.base_url, path), body, Duration::from_millis(timeout_ms))
            .await
            .map_err(|e| match e {
                HttpError::Timeout => OllamaError::new(
                    OllamaErrorKind::Timeout,
                    format!("Ollama 응답이 {}초 안에 오지 않았습니다.", (timeout_ms as f64 / 1000.0).round()),
                ),
                HttpError::Connection(cause) => OllamaError::new(
                    OllamaErrorKind::Connection,
                    format!("Ollama({})에 연결할 수 없습니다 ({cause}).", self.base_url),
                ),
            })?;
        if !(200..300).contains(&res.status) {
            let msg = serde_json::from_str::<Value>(&res.body)
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| res.body.clone());
            let msg: String = msg.chars().take(300).collect();
            return Err(match res.status {
                404 => OllamaError::new(OllamaErrorKind::Model, format!("모델을 찾을 수 없습니다: {msg}")),
                s if s >= 500 => OllamaError::new(OllamaErrorKind::Http, format!("Ollama 서버 오류 {s}: {msg}")),
                s => OllamaError::new(OllamaErrorKind::Model, format!("Ollama 요청 오류 {s}: {msg}")),
            });
        }
        serde_json::from_str(&res.body).map_err(|_| OllamaError::new(OllamaErrorKind::Parse, "Ollama 응답을 읽을 수 없습니다."))
    }

    pub async fn version(&self) -> Result<String, OllamaError> {
        let r = self.request("/api/version", None, 5_000).await?;
        Ok(r.get("version").and_then(Value::as_str).unwrap_or("?").to_string())
    }

    /// 설치된 모델 목록. 임베딩 모델 여부는 /api/show 의 capabilities 로 가린다.
    pub async fn models(&self) -> Result<Vec<OllamaModel>, OllamaError> {
        let r = self.request("/api/tags", None, 8_000).await?;
        let list = r.get("models").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(join_all(list.iter().map(|m| async move {
            let name = m.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            let family = m.pointer("/details/family").and_then(Value::as_str).unwrap_or("");
            let mut embedding = EMBED_NAME.is_match(&name) || BERT.is_match(family);
            // 실패하면 이름으로 짐작한 값을 쓴다.
            if let Ok(show) = self.request("/api/show", Some(json!({ "model": name })), 5_000).await
                && let Some(caps) = show.get("capabilities").and_then(Value::as_array)
            {
                let has = |c: &str| caps.iter().any(|x| x.as_str() == Some(c));
                embedding = has("embedding") && !has("completion");
            }
            let size = m.get("size").and_then(Value::as_f64).unwrap_or(0.0);
            OllamaModel { name, size_gb: (size / 1e9 * 10.0).round() / 10.0, embedding }
        }))
        .await)
    }

    pub async fn embed(&self, model: &str, input: &[String]) -> Result<Vec<Vec<f32>>, OllamaError> {
        let r = self.request("/api/embed", Some(json!({ "model": model, "input": input, "truncate": true })), 120_000).await?;
        let bad = || OllamaError::new(OllamaErrorKind::Parse, "임베딩 응답 형식이 올바르지 않습니다.");
        let list = r.get("embeddings").and_then(Value::as_array).ok_or_else(bad)?;
        if list.len() != input.len() {
            return Err(bad());
        }
        list.iter()
            .map(|v| {
                v.as_array()
                    .ok_or_else(bad)?
                    .iter()
                    .map(|x| x.as_f64().map(|f| f as f32).ok_or_else(bad))
                    .collect::<Result<Vec<f32>, _>>()
            })
            .collect()
    }

    pub async fn chat(&self, model: &str, messages: Value, format: Value, options: Value) -> Result<String, OllamaError> {
        let mut body = json!({
            "model": model,
            "messages": messages,
            "format": format,
            "options": options,
            "stream": false,
            "think": false,
            "keep_alive": "30m",
        });
        let r = match self.request("/api/chat", Some(body.clone()), 300_000).await {
            Ok(r) => r,
            // 오래된 Ollama 는 think 옵션을 모를 수 있다.
            Err(e) if e.kind == OllamaErrorKind::Model && THINK.is_match(&e.message) => {
                body.as_object_mut().map(|o| o.remove("think"));
                self.request("/api/chat", Some(body), 300_000).await?
            }
            Err(e) => return Err(e),
        };
        r.pointer("/message/content")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| OllamaError::new(OllamaErrorKind::Parse, "모델 응답이 비어 있습니다."))
    }
}
