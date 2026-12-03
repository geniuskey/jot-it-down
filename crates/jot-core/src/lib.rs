//! 일단적어의 모든 데이터 동작. 데스크톱 앱(src-tauri)과 브라우저 미리보기 서버(jot-preview)가 같은 것을 쓴다.
//!
//! 화면은 `Core::dispatch(method, args)` 하나로 부른다. 메서드 이름과 인자·반환 모양은
//! src/shared/types.ts 의 `RpcMethods` 와 같다.

pub mod ai;
pub mod db;
pub mod errors;
pub mod export;
pub mod plain;
pub mod settings;
pub mod store;
pub mod text;
pub mod types;

use ai::http::{Http, ReqwestHttp};
use ai::ollama::OllamaClient;
use ai::worker::AiWorker;
use db::Db;
pub use errors::{ErrorCode, Result, RpcError};
use serde::Serialize;
use serde_json::{json, Value};
use settings::normalize_base_url;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use store::{StickyPatch, Store};
use types::{AiTestResult, AppInfo, CoreEvent, Settings, StickyColor};

/// 지금 시각(ms). 테스트에서 바꿔 끼운다.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
pub type LogFn = Arc<dyn Fn(&str) + Send + Sync>;
type Listener = Box<dyn Fn(&CoreEvent) + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(|| chrono::Utc::now().timestamp_millis())
}

pub struct CoreOptions {
    pub data_dir: PathBuf,
    pub version: String,
    pub http: Option<Arc<dyn Http>>,
    pub now: Option<Clock>,
    /// 편집 뒤 AI가 다시 분석하기까지 기다리는 시간(ms).
    pub edit_settle_ms: i64,
    pub log: Option<LogFn>,
}

impl CoreOptions {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        CoreOptions { data_dir: data_dir.into(), version: "0.0.0".into(), http: None, now: None, edit_settle_ms: 8_000, log: None }
    }
}

/// core 와 AI 작업자가 함께 쓰는 것.
pub(crate) struct Shared {
    store: Mutex<Store>,
    settings: RwLock<Settings>,
    listeners: RwLock<Vec<Listener>>,
    pub(crate) now: Clock,
    pub(crate) http: Arc<dyn Http>,
    pub(crate) log: LogFn,
}

impl Shared {
    pub(crate) fn with_store<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut store)
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn emit(&self, e: CoreEvent) {
        let listeners = self.listeners.read().unwrap_or_else(|e| e.into_inner());
        for l in listeners.iter() {
            // 듣는 쪽이 잘못되어도 core 는 계속 간다.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| l(&e)));
        }
    }
}

pub struct Core {
    shared: Arc<Shared>,
    pub worker: Arc<AiWorker>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    version: String,
}

fn to_value<T: Serialize>(v: T) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| RpcError::internal(e.to_string()))
}

impl Core {
    /// 데이터 폴더를 만들고 DB 를 연다. AI 작업자는 `start_worker` 로 따로 시작한다.
    pub fn open(opts: CoreOptions) -> Result<Core> {
        std::fs::create_dir_all(&opts.data_dir)?;
        let db_path = opts.data_dir.join("jot.db");
        let db = Db::open(&db_path)?;
        let now = opts.now.unwrap_or_else(system_clock);
        let mut store = Store::new(db, now.clone(), opts.edit_settle_ms);
        store.purge_deleted()?;
        store.reset_running()?;
        let settings = store.get_settings()?;
        store.ai_enabled = settings.ai.enabled;
        let shared = Arc::new(Shared {
            store: Mutex::new(store),
            settings: RwLock::new(settings),
            listeners: RwLock::new(Vec::new()),
            now,
            http: opts.http.unwrap_or_else(|| Arc::new(ReqwestHttp::new())),
            log: opts.log.unwrap_or_else(|| Arc::new(|m| eprintln!("[jot] {m}"))),
        });
        let worker = Arc::new(AiWorker::new(shared.clone()));
        Ok(Core { shared, worker, data_dir: opts.data_dir, db_path, version: opts.version })
    }

    /// AI 작업 루프를 지금 tokio 런타임에 띄운다.
    pub fn start_worker(&self) {
        tokio::spawn(self.worker.clone().run());
    }

    pub fn settings(&self) -> Settings {
        self.shared.settings()
    }

    pub fn on(&self, listener: impl Fn(&CoreEvent) + Send + Sync + 'static) {
        self.shared.listeners.write().unwrap_or_else(|e| e.into_inner()).push(Box::new(listener));
    }

    fn emit(&self, e: CoreEvent) {
        self.shared.emit(e);
    }

    fn emit_ai_status(&self) {
        self.worker.emit_status();
    }

    fn with_store<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        self.shared.with_store(f)
    }

    /// 내보내기용 메모 전체(오래된 순).
    pub fn export_rows(&self) -> Result<Vec<types::Memo>> {
        self.with_store(|s| s.export_rows())
    }

    pub async fn call(&self, method: &str, args: Value) -> Result<Value> {
        self.dispatch(method, &args).await
    }

    pub async fn dispatch(&self, method: &str, raw_args: &Value) -> Result<Value> {
        let empty = Value::Object(Default::default());
        let a = if raw_args.is_object() { raw_args } else { &empty };
        match method {
            "memo.create" => {
                let body = req_str(a, "body")?;
                let draft_id = opt_str(a, "draftId");
                let memo = self.with_store(|s| s.create_memo(&body, draft_id.as_deref()))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![memo.id]) });
                if draft_id.is_some() {
                    self.emit(CoreEvent::DraftsChanged);
                }
                self.worker.wake();
                self.emit_ai_status();
                to_value(memo)
            }
            "memo.get" => {
                let id = req_int(a, "id")?;
                to_value(self.with_store(|s| s.get_detail(id))?)
            }
            "memo.update" => {
                let id = req_int(a, "id")?;
                let body = req_str(a, "body")?;
                let memo = self.with_store(|s| s.update_memo(id, &body))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![memo.id]) });
                self.worker.wake();
                self.emit_ai_status();
                to_value(memo)
            }
            "memo.delete" => {
                let id = req_int(a, "id")?;
                self.with_store(|s| s.delete_memo(id))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![id]) });
                self.emit_ai_status();
                Ok(Value::Null)
            }
            "memo.restore" => {
                let id = req_int(a, "id")?;
                self.with_store(|s| s.restore_memo(id))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![id]) });
                self.worker.wake();
                self.emit_ai_status();
                Ok(Value::Null)
            }
            "memo.list" => {
                let (tag_id, limit, offset) = (opt_int(a, "tagId"), opt_int(a, "limit"), opt_int(a, "offset"));
                let sticky = opt_bool(a, "sticky").unwrap_or(false);
                let (items, total) = self.with_store(|s| s.list_memos(tag_id, sticky, limit, offset))?;
                Ok(json!({ "items": to_value(items)?, "total": total }))
            }
            "memo.setTitle" => {
                let id = req_int(a, "id")?;
                let title = match a.get("title") {
                    None | Some(Value::Null) => None,
                    Some(_) => Some(req_str(a, "title")?),
                };
                let memo = self.with_store(|s| s.set_title(id, title.as_deref()))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![memo.id]) });
                to_value(memo)
            }
            "memo.addTag" => {
                let id = req_int(a, "id")?;
                let name = req_str(a, "name")?;
                let memo = self.with_store(|s| s.add_tag(id, &name))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![memo.id]) });
                to_value(memo)
            }
            "memo.removeTag" => {
                let id = req_int(a, "id")?;
                let tag_id = req_int(a, "tagId")?;
                let memo = self.with_store(|s| s.remove_tag(id, tag_id))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![memo.id]) });
                to_value(memo)
            }
            "memo.hideRelated" => {
                let id = req_int(a, "id")?;
                let related_id = req_int(a, "relatedId")?;
                self.with_store(|s| s.hide_related(id, related_id))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![id, related_id]) });
                Ok(Value::Null)
            }
            "search" => {
                let query = req_str(a, "query")?;
                let (limit, tag_id) = (opt_int(a, "limit"), opt_int(a, "tagId"));
                let sticky = opt_bool(a, "sticky").unwrap_or(false);
                to_value(self.with_store(|s| s.search(&query, limit, tag_id, sticky))?)
            }
            "tag.list" => to_value(self.with_store(|s| s.list_tags())?),
            "sticky.create" => {
                let body = req_str(a, "body")?;
                let color = opt_color(a)?.unwrap_or_default();
                let on_top = opt_bool(a, "onTop").unwrap_or(false);
                let bounds = opt_bounds(a)?;
                let memo = self.with_store(|s| s.create_sticky(&body, color, on_top, bounds))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![memo.id]) });
                self.worker.wake();
                self.emit_ai_status();
                to_value(memo)
            }
            "sticky.open" => {
                let id = req_int(a, "memoId")?;
                let color = opt_color(a)?;
                let sticky = self.with_store(|s| s.open_sticky(id, color))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![id]) });
                to_value(sticky)
            }
            "sticky.update" => {
                let id = req_int(a, "memoId")?;
                let patch = StickyPatch {
                    color: opt_color(a)?,
                    open: opt_bool(a, "open"),
                    on_top: opt_bool(a, "onTop"),
                    bounds: opt_bounds(a)?,
                };
                let sticky = self.with_store(|s| s.update_sticky(id, &patch))?;
                if patch.visible() {
                    self.emit(CoreEvent::MemosChanged { ids: Some(vec![id]) });
                }
                to_value(sticky)
            }
            "sticky.remove" => {
                let id = req_int(a, "memoId")?;
                self.with_store(|s| s.remove_sticky(id))?;
                self.emit(CoreEvent::MemosChanged { ids: Some(vec![id]) });
                Ok(Value::Null)
            }
            "sticky.get" => {
                let id = req_int(a, "memoId")?;
                to_value(self.with_store(|s| s.get_sticky(id))?)
            }
            "sticky.list" => {
                let open_only = opt_bool(a, "open").unwrap_or(false);
                to_value(self.with_store(|s| s.list_stickies(open_only))?)
            }
            "draft.save" => {
                let id = req_str(a, "id")?;
                let body = req_str(a, "body")?;
                let d = self.with_store(|s| s.save_draft(&id, &body))?;
                self.emit(CoreEvent::DraftsChanged);
                to_value(d)
            }
            "draft.get" => {
                let id = req_str(a, "id")?;
                to_value(self.with_store(|s| s.get_draft(&id))?)
            }
            "draft.list" => to_value(self.with_store(|s| s.list_drafts())?),
            "draft.delete" => {
                let id = req_str(a, "id")?;
                self.with_store(|s| s.delete_draft(&id))?;
                self.emit(CoreEvent::DraftsChanged);
                Ok(Value::Null)
            }
            "settings.get" => to_value(self.settings()),
            "settings.update" => {
                let before = self.settings();
                let next = self.with_store(|s| {
                    let next = s.update_settings(a)?;
                    s.ai_enabled = next.ai.enabled;
                    Ok(next)
                })?;
                *self.shared.settings.write().unwrap_or_else(|e| e.into_inner()) = next.clone();
                self.emit(CoreEvent::SettingsChanged { settings: next.clone() });
                if before.ai != next.ai {
                    self.worker.settings_changed();
                    if before.ai.enabled != next.ai.enabled {
                        self.emit(CoreEvent::MemosChanged { ids: None });
                    }
                }
                to_value(next)
            }
            "ai.status" => to_value(self.worker.status()?),
            "ai.test" => {
                let base_url = req_str(a, "baseUrl")?;
                to_value(self.test_ollama(&base_url).await)
            }
            "ai.retry" => {
                let id = opt_int(a, "id");
                let st = self.worker.retry(id)?;
                self.emit(CoreEvent::MemosChanged { ids: id.map(|i| vec![i]) });
                to_value(st)
            }
            "ai.reanalyzeAll" => to_value(self.worker.reanalyze_all()?),
            "export.markdown" => {
                let folder = a.get("mode").and_then(Value::as_str) == Some("folder");
                let path = PathBuf::from(req_str(a, "path")?);
                if !is_absolute(&path) {
                    return Err(RpcError::invalid("내보낼 위치가 올바르지 않습니다."));
                }
                let rows = self.export_rows()?;
                let now = (self.shared.now)();
                to_value(export::export_markdown(&rows, folder, &path, now)?)
            }
            "app.info" => to_value(AppInfo {
                version: self.version.clone(),
                data_dir: self.data_dir.to_string_lossy().into_owned(),
                db_path: self.db_path.to_string_lossy().into_owned(),
                memo_count: self.with_store(|s| s.memo_count())?,
            }),
            _ => Err(RpcError::invalid(format!("알 수 없는 요청: {method}"))),
        }
    }

    pub async fn test_ollama(&self, raw_url: &str) -> AiTestResult {
        let fail = |error: String| AiTestResult { ok: false, version: None, models: vec![], error: Some(error) };
        let base_url = match normalize_base_url(raw_url) {
            Ok(u) => u,
            Err(e) => return fail(e.message),
        };
        let client = OllamaClient::new(&base_url, self.shared.http.clone());
        let version = match client.version().await {
            Ok(v) => v,
            Err(e) => return fail(e.message),
        };
        match client.models().await {
            Ok(models) => AiTestResult { ok: true, version: Some(version), models, error: None },
            Err(e) => fail(e.message),
        }
    }

    /// 작업자를 멈추고 DB 를 닫는다.
    pub async fn close(&self) {
        self.worker.stop().await;
        let _ = self.with_store(|s| s.close());
    }
}

/// Windows 의 `/foo` 도 절대 경로로 본다(Node path.isAbsolute 와 같게).
fn is_absolute(p: &Path) -> bool {
    p.is_absolute() || p.has_root()
}

fn req_str(a: &Value, name: &str) -> Result<String> {
    match a.get(name) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(RpcError::invalid(format!("{name} 값이 필요합니다."))),
    }
}

fn opt_str(a: &Value, name: &str) -> Option<String> {
    match a.get(name) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// JavaScript `Number(v)` 를 정수로. 정수가 아니면 None.
fn js_int(v: &Value) -> Option<i64> {
    let f = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse::<f64>().ok()? }
        }
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Null => 0.0,
        _ => return None,
    };
    (f.is_finite() && f.fract() == 0.0).then_some(f as i64)
}

fn opt_bool(a: &Value, name: &str) -> Option<bool> {
    a.get(name).and_then(Value::as_bool)
}

fn opt_color(a: &Value) -> Result<Option<StickyColor>> {
    match a.get("color") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => StickyColor::parse(s).map(Some).ok_or_else(|| RpcError::invalid(format!("모르는 색입니다: {s}"))),
        Some(_) => Err(RpcError::invalid("color 값이 올바르지 않습니다.")),
    }
}

/// x, y, w, h 가 모두 있으면 자리와 크기. 하나도 없으면 None. 크기는 너무 작거나 크지 않게 맞춘다.
fn opt_bounds(a: &Value) -> Result<Option<(i64, i64, i64, i64)>> {
    let keys = ["x", "y", "w", "h"];
    let given = keys.iter().filter(|k| !matches!(a.get(**k), None | Some(Value::Null))).count();
    if given == 0 {
        return Ok(None);
    }
    if given != 4 {
        return Err(RpcError::invalid("x, y, w, h 를 함께 주어야 합니다."));
    }
    let x = req_int(a, "x")?;
    let y = req_int(a, "y")?;
    let w = req_int(a, "w")?.clamp(160, 4000);
    let h = req_int(a, "h")?.clamp(120, 4000);
    Ok(Some((x, y, w, h)))
}

fn req_int(a: &Value, name: &str) -> Result<i64> {
    a.get(name).and_then(js_int).ok_or_else(|| RpcError::invalid(format!("{name} 값이 올바르지 않습니다.")))
}

fn opt_int(a: &Value, name: &str) -> Option<i64> {
    match a.get(name) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => js_int(v),
    }
}

/// 화면으로 돌려보내는 응답: { ok: true, value } 또는 { ok: false, error: { code, message } }.
pub fn to_response(r: Result<Value>) -> Value {
    match r {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}
