//! tests/core/helpers.ts 를 옮긴 것: 임시 폴더, 시계, 테스트용 core, 가짜 Ollama, 기본 응답, drain.
#![allow(dead_code)]

use jot_core::ai::candidates::grams;
use jot_core::ai::http::{BoxFuture, Http, HttpError, HttpResponse};
use jot_core::ai::worker::StepResult;
use jot_core::{Clock, Core, CoreOptions, LogFn, RpcError};
use regex::Regex;
use serde_json::{json, Value};
use std::future::Future;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// 테스트가 끝나면(값이 사라지면) 지워지는 임시 폴더.
pub fn temp_dir() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("jot-test-").tempdir().expect("임시 폴더를 만들지 못함")
}

/// 손으로 돌리는 시계. 2026-12-03T05:00:00Z 에서 시작한다.
#[derive(Clone)]
pub struct TestClock {
    t: Arc<AtomicI64>,
}

pub const CLOCK_START: i64 = 1_764_738_000_000; // Date.UTC(2026, 11, 3, 5, 0, 0)

impl TestClock {
    pub fn new() -> Self {
        Self::at(CLOCK_START)
    }
    pub fn at(t: i64) -> Self {
        TestClock { t: Arc::new(AtomicI64::new(t)) }
    }
    pub fn t(&self) -> i64 {
        self.t.load(Ordering::SeqCst)
    }
    pub fn set(&self, t: i64) {
        self.t.store(t, Ordering::SeqCst);
    }
    pub fn tick(&self, ms: i64) -> i64 {
        self.t.fetch_add(ms, Ordering::SeqCst) + ms
    }
    pub fn now(&self) -> Clock {
        let t = self.t.clone();
        Arc::new(move || t.load(Ordering::SeqCst))
    }
}

impl Default for TestClock {
    fn default() -> Self {
        Self::new()
    }
}

/// makeCore 의 Partial<CoreOptions>.
#[derive(Default)]
pub struct Opts {
    pub data_dir: Option<PathBuf>,
    pub http: Option<Arc<dyn Http>>,
    pub now: Option<Clock>,
    pub log: Option<LogFn>,
}

/// 테스트용 core. 데이터 폴더를 따로 주지 않았으면 임시 폴더를 함께 들고 있다가 같이 지운다.
pub struct TestCore {
    // 선언 순서대로 사라진다: core(DB) 를 먼저 닫고 폴더를 지운다.
    pub core: Core,
    _dir: Option<tempfile::TempDir>,
}

impl Deref for TestCore {
    type Target = Core;
    fn deref(&self) -> &Core {
        &self.core
    }
}

impl TestCore {
    /// core.call 이 성공해야 한다.
    pub async fn ok(&self, method: &str, args: Value) -> Value {
        match self.core.call(method, args.clone()).await {
            Ok(v) => v,
            Err(e) => panic!("{method} {args} 실패: {:?} {}", e.code, e.message),
        }
    }

    /// core.call 이 실패해야 한다(rejects).
    pub async fn err(&self, method: &str, args: Value) -> RpcError {
        match self.core.call(method, args.clone()).await {
            Ok(v) => panic!("{method} {args} 가 실패해야 하는데 성공함: {v}"),
            Err(e) => e,
        }
    }
}

/// 작업자는 띄우지 않고(startWorker: false), 편집 뒤 기다림 없이(editSettleMs: 0) 연다.
pub fn make_core(opts: Opts) -> TestCore {
    let (data_dir, dir) = match opts.data_dir {
        Some(d) => (d, None),
        None => {
            let d = temp_dir();
            (d.path().to_path_buf(), Some(d))
        }
    };
    let mut o = CoreOptions::new(data_dir);
    o.edit_settle_ms = 0;
    o.http = opts.http;
    o.now = opts.now;
    o.log = opts.log;
    let core = Core::open(o).expect("core 를 열지 못함");
    TestCore { core, _dir: dir }
}

pub fn make_default_core() -> TestCore {
    make_core(Opts::default())
}

// ---- JSON 도우미 ----

/// 배열의 각 항목에서 id 를 뽑는다.
pub fn ids(list: &Value) -> Vec<i64> {
    list.as_array()
        .unwrap_or_else(|| panic!("배열이 아님: {list}"))
        .iter()
        .map(|x| x["id"].as_i64().unwrap_or_else(|| panic!("id 가 없음: {x}")))
        .collect()
}

pub fn id(v: &Value) -> i64 {
    v["id"].as_i64().unwrap_or_else(|| panic!("id 가 없음: {v}"))
}

/// JavaScript 문자열 length(UTF-16 코드 단위 수).
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JavaScript s.slice(0, n) (UTF-16 코드 단위 기준).
pub fn js_slice(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// vitest toMatchObject: expected 에 적은 키만 같으면 된다(객체는 재귀, 배열은 길이와 항목별로).
pub fn matches_object(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => e.iter().all(|(k, ev)| a.get(k).is_some_and(|av| matches_object(av, ev))),
        (Value::Array(a), Value::Array(e)) => a.len() == e.len() && a.iter().zip(e).all(|(av, ev)| matches_object(av, ev)),
        _ => actual == expected,
    }
}

#[track_caller]
pub fn assert_match(actual: &Value, expected: Value) {
    assert!(matches_object(actual, &expected), "toMatchObject 실패\n  실제: {actual}\n  기대: {expected}");
}

// ---- 가짜 Ollama ----

#[derive(Debug, Clone, PartialEq)]
pub struct ChatCandidate {
    pub r#ref: i64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub new_memo: String,
    pub candidates: Vec<ChatCandidate>,
    pub existing_tags: Vec<String>,
    pub raw: String,
}

/// 응답: 문자열(Value::String)이면 그대로, 아니면 JSON 으로 적어 돌려준다.
pub type ChatHandler = Arc<dyn Fn(ChatRequest) -> BoxFuture<'static, Value> + Send + Sync>;

/// 글자 조각을 해시한 결정적 임베딩: 겹치는 글자가 많을수록 가깝다.
pub fn fake_embedding(text: &str, dim: usize) -> Vec<i64> {
    let mut v = vec![0i64; dim];
    for g in grams(text).list {
        let mut h: u32 = 0;
        for ch in g.chars() {
            h = h.wrapping_mul(31).wrapping_add(ch as u32);
        }
        v[h as usize % dim] += 1;
    }
    v
}

static CANDIDATE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^#([0-9]+) \([^)]*\)(?: \[태그: [^\]]*\])? (.*)$").unwrap());

fn parse_user_prompt(content: &str) -> (String, Vec<ChatCandidate>, Vec<String>) {
    let new_memo = content.split("<<<\n").nth(1).map(|s| s.split("\n>>>").next().unwrap_or("")).unwrap_or("").to_string();
    let tag_line = content.split("[기존 태그]").nth(1).and_then(|s| s.split('\n').nth(1)).unwrap_or("");
    let existing_tags = if tag_line == "(아직 없음)" {
        vec![]
    } else {
        tag_line.split(", ").filter(|s| !s.is_empty()).map(str::to_string).collect()
    };
    let candidates = CANDIDATE_LINE
        .captures_iter(content)
        .map(|m| ChatCandidate { r#ref: m[1].parse().unwrap(), text: m[2].to_string() })
        .collect();
    (new_memo, candidates, existing_tags)
}

/// 비동기 응답 함수를 ChatHandler 로.
pub fn chat_async<F, Fut>(f: F) -> ChatHandler
where
    F: Fn(ChatRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Value> + Send + 'static,
{
    Arc::new(move |req| Box::pin(f(req)))
}

/// 바로 답하는 응답 함수를 ChatHandler 로.
pub fn chat_sync<F>(f: F) -> ChatHandler
where
    F: Fn(&ChatRequest) -> Value + Send + Sync + 'static,
{
    Arc::new(move |req| {
        let out = f(&req);
        Box::pin(async move { out })
    })
}

/// Ollama HTTP API 흉내. offline 이면 연결 거부처럼 실패한다.
pub struct FakeOllama {
    offline: AtomicBool,
    embed_fails: AtomicBool,
    calls: Mutex<Vec<String>>,
    chat_handler: Mutex<ChatHandler>,
}

impl FakeOllama {
    pub fn new() -> Arc<Self> {
        Arc::new(FakeOllama {
            offline: AtomicBool::new(false),
            embed_fails: AtomicBool::new(false),
            calls: Mutex::new(Vec::new()),
            chat_handler: Mutex::new(chat_sync(default_chat)),
        })
    }

    pub fn http(self: &Arc<Self>) -> Arc<dyn Http> {
        self.clone()
    }

    pub fn set_offline(&self, v: bool) {
        self.offline.store(v, Ordering::SeqCst);
    }

    pub fn set_embed_fails(&self, v: bool) {
        self.embed_fails.store(v, Ordering::SeqCst);
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    pub fn chat_handler(&self) -> ChatHandler {
        self.chat_handler.lock().unwrap().clone()
    }

    pub fn set_chat_handler(&self, h: ChatHandler) {
        *self.chat_handler.lock().unwrap() = h;
    }

    pub fn on_chat(&self, f: impl Fn(&ChatRequest) -> Value + Send + Sync + 'static) {
        self.set_chat_handler(chat_sync(f));
    }

    async fn respond(&self, url: String, body: Option<Value>) -> Result<HttpResponse, HttpError> {
        self.calls.lock().unwrap().push(url.clone());
        if self.offline.load(Ordering::SeqCst) {
            return Err(HttpError::Connection("ECONNREFUSED".into()));
        }
        let path = url::Url::parse(&url).map(|u| u.path().to_string()).unwrap_or_default();
        let body = body.unwrap_or_else(|| json!({}));
        let json = |v: Value, status: u16| Ok(HttpResponse { status, body: v.to_string() });
        match path.as_str() {
            "/api/version" => json(json!({ "version": "fake-1.0" }), 200),
            "/api/tags" => json(
                json!({
                    "models": [
                        { "name": "chat-model", "size": 4e9, "details": { "family": "qwen" } },
                        { "name": "embed-model", "size": 1e9, "details": { "family": "qwen3" } },
                    ],
                }),
                200,
            ),
            "/api/show" => {
                let caps = if body["model"] == "embed-model" { json!(["embedding"]) } else { json!(["completion"]) };
                json(json!({ "capabilities": caps }), 200)
            }
            "/api/embed" => {
                if self.embed_fails.load(Ordering::SeqCst) {
                    return json(json!({ "error": "embedding failed" }), 500);
                }
                let input = body["input"].as_array().cloned().unwrap_or_default();
                let embeddings: Vec<Vec<i64>> = input.iter().map(|t| fake_embedding(t.as_str().unwrap_or(""), 64)).collect();
                json(json!({ "embeddings": embeddings }), 200)
            }
            "/api/chat" => {
                let user = body["messages"]
                    .as_array()
                    .and_then(|ms| ms.iter().find(|m| m["role"] == "user"))
                    .and_then(|m| m["content"].as_str())
                    .expect("user 메시지가 없음")
                    .to_string();
                let (new_memo, candidates, existing_tags) = parse_user_prompt(&user);
                let req = ChatRequest {
                    model: body["model"].as_str().unwrap_or("").to_string(),
                    new_memo,
                    candidates,
                    existing_tags,
                    raw: user,
                };
                let handler = self.chat_handler();
                let out = handler(req).await;
                let content = match out {
                    Value::String(s) => s,
                    v => v.to_string(),
                };
                json(json!({ "message": { "role": "assistant", "content": content } }), 200)
            }
            _ => json(json!({ "error": "not found" }), 404),
        }
    }
}

impl Http for FakeOllama {
    fn request(&self, url: String, body: Option<Value>, _timeout: Duration) -> BoxFuture<'_, Result<HttpResponse, HttpError>> {
        Box::pin(self.respond(url, body))
    }
}

/// 기본 응답: 첫 줄을 제목으로, '빈자리'가 함께 나오는 후보를 관련으로 고른다.
pub fn default_chat(req: &ChatRequest) -> Value {
    let title = js_slice(req.new_memo.split('\n').next().unwrap_or(""), 20);
    let mut tags: Vec<&str> = Vec::new();
    if req.new_memo.contains("좌석") || req.new_memo.contains("빈자리") {
        tags.push(if req.existing_tags.iter().any(|t| t == "좌석 배치") { "좌석 배치" } else { "좌석배치" });
    }
    if req.new_memo.contains("반도체") || req.new_memo.contains("카메라") {
        tags.push("장비");
    }
    let judgments: Vec<Value> = req
        .candidates
        .iter()
        .map(|c| {
            if c.text.contains("빈자리") && req.new_memo.contains("빈자리") {
                json!({ "ref": c.r#ref, "shared": "둘 다 빈자리를 써서 자리를 옮기는 방법", "verdict": "관련" })
            } else {
                json!({ "ref": c.r#ref, "shared": "없음", "verdict": "무관" })
            }
        })
        .collect();
    json!({ "title": title, "tags": tags, "judgments": judgments })
}

/// 한 번 열면 계속 열려 있는 문(풀린 Promise 처럼).
#[derive(Clone)]
pub struct Gate {
    tx: Arc<tokio::sync::watch::Sender<bool>>,
}

impl Gate {
    pub fn new() -> Self {
        Gate { tx: Arc::new(tokio::sync::watch::Sender::new(false)) }
    }
    pub fn release(&self) {
        self.tx.send_replace(true);
    }
    pub async fn wait(&self) {
        let mut rx = self.tx.subscribe();
        let _ = rx.wait_for(|open| *open).await;
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

pub async fn enable_ai(core: &TestCore, embed: bool) -> Value {
    core.ok(
        "settings.update",
        json!({
            "ai": {
                "enabled": true,
                "baseUrl": "http://studio.test:11434",
                "chatModel": "chat-model",
                "embedModel": if embed { "embed-model" } else { "" },
            }
        }),
    )
    .await
}

pub async fn drain_max(core: &Core, max: usize) -> StepResult {
    for _ in 0..max {
        let r = core.worker.run_once().await;
        if matches!(r, StepResult::Idle | StepResult::Disabled | StepResult::Offline) {
            return r;
        }
    }
    panic!("작업이 끝나지 않음");
}

pub async fn drain(core: &Core) -> StepResult {
    drain_max(core, 50).await
}
