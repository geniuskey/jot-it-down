//! 브라우저 미리보기: 같은 core 를 HTTP 로 열어 화면을 확인한다(창·전역 단축키·트레이는 없음).
//!   npm run preview:web   → http://127.0.0.1:4310
//! 원격에서 볼 때는 tailscale serve 로 이 포트를 연다.

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use jot_core::types::CoreEvent;
use jot_core::{to_response, Core, CoreOptions, RpcError};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

struct App {
    core: Core,
    events: broadcast::Sender<CoreEvent>,
    root: PathBuf,
}

type Shared = Arc<App>;

/// 미리보기에서는 서버 파일 시스템에 쓰는 요청을 막는다.
const BLOCKED: &[&str] = &["export.markdown"];

#[derive(Deserialize)]
struct RpcRequest {
    method: String,
    #[serde(default)]
    args: Value,
}

async fn rpc(State(app): State<Shared>, Json(req): Json<RpcRequest>) -> Json<Value> {
    if BLOCKED.contains(&req.method.as_str()) {
        return Json(to_response(Err(RpcError::invalid("미리보기에서는 쓸 수 없습니다."))));
    }
    Json(to_response(app.core.dispatch(&req.method, &req.args).await))
}

async fn event_stream(State(app): State<Shared>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(app.events.subscribe()).filter_map(|e| {
        let e = e.ok()?;
        Some(Ok(Event::default().data(serde_json::to_string(&e).ok()?)))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(25)).text("ping"))
}

/// RFC 5987 파일 이름(한글 포함).
fn encode_filename(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn export(State(app): State<Shared>) -> Response {
    let now = chrono::Utc::now().timestamp_millis();
    let rows = match app.core.export_rows() {
        Ok(r) => r,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(to_response(Err(e)))).into_response(),
    };
    let name = encode_filename(&format!("일단적어-{}.md", jot_core::text::date_local(now)));
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{name}")),
        ],
        jot_core::export::render_single(&rows, now),
    )
        .into_response()
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
}

async fn static_file(State(app): State<Shared>, uri: Uri) -> Response {
    let rel = uri.path().trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let rel = Path::new(rel);
    // 화면 폴더 밖으로 나가는 경로는 거절한다.
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return not_found();
    }
    let file = app.root.join(rel);
    match tokio::fs::read(&file).await {
        Ok(bytes) => {
            let mut res = Response::new(Body::from(bytes));
            res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(&file)));
            res
        }
        Err(_) => not_found(),
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(4310);
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let root = workspace_root();
    let data_dir = std::env::var_os("JOT_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| root.join(".data").join("web-preview"));

    let mut opts = CoreOptions::new(&data_dir);
    opts.version = "web-preview".into();
    opts.log = Some(Arc::new(|m| println!("[core] {m}")));
    let core = Core::open(opts).unwrap_or_else(|e| panic!("데이터를 열 수 없습니다: {e}"));
    let (events, _) = broadcast::channel(256);
    let tx = events.clone();
    core.on(move |e| {
        let _ = tx.send(e.clone());
    });
    core.start_worker();

    let app = Arc::new(App { core, events, root: root.join("out").join("renderer") });
    let router = Router::new()
        .route("/api/rpc", post(rpc))
        .route("/api/events", get(event_stream))
        .route("/api/export", get(export))
        .fallback(static_file)
        .with_state(app.clone());

    let listener = tokio::net::TcpListener::bind((host.as_str(), port)).await.unwrap_or_else(|e| panic!("{host}:{port} 를 열 수 없습니다: {e}"));
    println!("일단적어 미리보기: http://{host}:{port}/  (데이터: {})", data_dir.display());
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .unwrap_or_else(|e| eprintln!("서버 오류: {e}"));
    app.core.close().await;
}
