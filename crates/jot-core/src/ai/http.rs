//! Ollama 로 보내는 HTTP. 테스트에서는 가짜 구현을 끼운다.

use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone)]
pub enum HttpError {
    /// 연결할 수 없음(이유를 짧게).
    Connection(String),
    Timeout,
}

pub trait Http: Send + Sync {
    /// body 가 있으면 JSON POST, 없으면 GET.
    fn request(&self, url: String, body: Option<Value>, timeout: Duration) -> BoxFuture<'_, Result<HttpResponse, HttpError>>;
}

pub struct ReqwestHttp {
    client: reqwest::Client,
}

impl ReqwestHttp {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        ReqwestHttp { client }
    }
}

impl Default for ReqwestHttp {
    fn default() -> Self {
        Self::new()
    }
}

/// 오류의 가장 안쪽 원인(예: "Connection refused (os error 61)").
fn root_cause(e: &reqwest::Error) -> String {
    let mut cur: &dyn std::error::Error = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    cur.to_string()
}

impl Http for ReqwestHttp {
    fn request(&self, url: String, body: Option<Value>, timeout: Duration) -> BoxFuture<'_, Result<HttpResponse, HttpError>> {
        Box::pin(async move {
            let req = match body {
                Some(b) => self
                    .client
                    .post(&url)
                    .header("content-type", "application/json")
                    .body(serde_json::to_vec(&b).unwrap_or_default()),
                None => self.client.get(&url),
            };
            let map = |e: reqwest::Error| if e.is_timeout() { HttpError::Timeout } else { HttpError::Connection(root_cause(&e)) };
            let res = req.timeout(timeout).send().await.map_err(map)?;
            let status = res.status().as_u16();
            let body = res.text().await.map_err(map)?;
            Ok(HttpResponse { status, body })
        })
    }
}
