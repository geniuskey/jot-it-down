//! 스티커 메모 창: 바탕화면에 붙여 두는 작은 메모 창. 하나에 메모 하나.
//!
//! - 어떤 스티커가 떠 있어야 하는지는 DB(stickies.open)가 정한다. 메모가 바뀌었다는 core 이벤트가 오면
//!   `reconcile` 이 창을 DB 에 맞춘다: 없는 창은 만들고, 닫히거나 지운 메모의 창은 없앤다(되돌리기도 된다).
//! - 새 스티커는 본문을 적기 전까지 메모가 없다(빈 메모는 저장하지 않는다). 처음 적으면 `create_memo` 로 만든다.
//! - 창을 옮기거나 크기를 바꾸면 잠시 뒤 자리를 저장하고, 다음 실행 때 그 자리에 다시 띄운다.
//!
//! 잠금 둘: `ops`(비동기)는 창을 만들고 없애는 일을 한 줄로 세운다(같은 메모의 창이 둘 생기지 않게).
//! `map` 은 짧게만 잡는 자료 잠금이다. 창 동작은 메인 스레드를 기다리므로 `map` 을 쥔 채 부르지 않는다.

use crate::{windows, Shared};
use jot_core::types::{Sticky, StickyColor};
use jot_core::{Result, RpcError};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, PhysicalPosition, Position, WebviewWindow};

pub const PREFIX: &str = "sticky-";
const DEFAULT_SIZE: (f64, f64) = (300.0, 300.0);
const MIN_SIZE: (f64, f64) = (200.0, 150.0);

pub fn is_sticky(label: &str) -> bool {
    label.starts_with(PREFIX)
}

struct Entry {
    /// 아직 아무것도 적지 않은 새 스티커는 None.
    memo_id: Option<i64>,
    title: String,
    /// 자리 저장을 미루는 데 쓰는 번호(움직일 때마다 올라간다).
    bounds_gen: u64,
    /// 화면이 준비되면 포커스를 줄지(새로 만든 것·직접 연 것).
    focus: bool,
}

#[derive(Default)]
pub struct Stickies {
    ops: tokio::sync::Mutex<()>,
    map: Mutex<HashMap<String, Entry>>,
    seq: AtomicU64,
    reconcile_queued: AtomicBool,
    browser_args: Option<String>,
}

impl Stickies {
    pub fn new(browser_args: Option<String>) -> Self {
        Stickies { browser_args, ..Default::default() }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn label_of(&self, memo_id: i64) -> Option<String> {
        self.map().iter().find(|(_, e)| e.memo_id == Some(memo_id)).map(|(l, _)| l.clone())
    }

    fn memo_of(&self, label: &str) -> Option<i64> {
        self.map().get(label).and_then(|e| e.memo_id)
    }

    fn next_label(&self) -> String {
        format!("{PREFIX}{}", self.seq.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

fn state(app: &AppHandle) -> Option<Shared> {
    app.try_state::<Shared>().map(|s| s.inner().clone())
}

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::internal(e.to_string())
}

fn window_title(title: &str) -> String {
    if title.is_empty() { "스티커 메모".into() } else { format!("{title} — 스티커 메모") }
}

/// 저장해 둔 자리가 지금 연결된 화면 안에 있는지(모니터를 떼었으면 다시 놓는다).
fn on_some_monitor(app: &AppHandle, x: i64, y: i64) -> bool {
    let Ok(monitors) = app.available_monitors() else { return true };
    // 창 머리띠(왼쪽 위 조금 안쪽)가 보여야 끌어 옮길 수 있다.
    let (px, py) = (x + 40, y + 16);
    monitors.iter().any(|m| {
        let (p, s) = (m.position(), m.size());
        px >= p.x as i64 && px < p.x as i64 + s.width as i64 && py >= p.y as i64 && py < p.y as i64 + s.height as i64
    })
}

/// 새 스티커의 자리: `near` 스티커 옆(오른쪽, 안 되면 비스듬히 아래), 없으면 마우스가 있는 화면의 오른쪽 위부터 계단식으로.
fn auto_place(app: &AppHandle, win: &WebviewWindow, near: Option<&WebviewWindow>, open_count: usize) {
    let Ok(size) = win.outer_size() else { return };
    let (w, h) = (size.width as i64, size.height as i64);
    let monitor = match near {
        Some(n) => n.current_monitor().ok().flatten(),
        None => app.cursor_position().ok().and_then(|c| app.monitor_from_point(c.x, c.y).ok().flatten()),
    }
    .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let (ax, ay, aw, ah) = (area.position.x as i64, area.position.y as i64, area.size.width as i64, area.size.height as i64);
    let gap = (12.0 * scale) as i64;
    let step = (32.0 * scale) as i64;
    let (mut x, mut y) = match near.and_then(|n| Some((n.outer_position().ok()?, n.outer_size().ok()?))) {
        Some((p, s)) => {
            let right = p.x as i64 + s.width as i64 + gap;
            if right + w <= ax + aw { (right, p.y as i64) } else { (p.x as i64 + step, p.y as i64 + step) }
        }
        None => {
            let k = (open_count % 8) as i64;
            (ax + aw - w - (40.0 * scale) as i64 - k * step, ay + (40.0 * scale) as i64 + k * step)
        }
    };
    x = x.clamp(ax, (ax + aw - w).max(ax));
    y = y.clamp(ay, (ay + ah - h).max(ay));
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x as i32, y as i32)));
}

struct Spec<'a> {
    memo_id: Option<i64>,
    color: StickyColor,
    on_top: bool,
    title: String,
    saved: Option<&'a Sticky>,
    near: Option<&'a WebviewWindow>,
    focus: bool,
}

/// 창을 숨긴 채 만들고 자리를 잡는다. 화면이 준비되면(`ready`) 보인다.
/// 같은 메모의 창이 둘 생기지 않도록 `ops` 를 쥐고 부른다.
fn spawn(app: &AppHandle, st: &Shared, spec: Spec<'_>) -> Result<WebviewWindow> {
    let s = &st.stickies;
    let label = s.next_label();
    let mut query = format!("view=sticky&color={}", spec.color.as_str());
    if let Some(id) = spec.memo_id {
        query.push_str(&format!("&memo={id}"));
    }
    let (w, h) = spec
        .saved
        .and_then(|v| Some((v.w? as f64, v.h? as f64)))
        .unwrap_or(DEFAULT_SIZE);
    let open_count = s.map().len();
    s.map().insert(
        label.clone(),
        Entry { memo_id: spec.memo_id, title: spec.title.clone(), bounds_gen: 0, focus: spec.focus },
    );
    let built = windows::builder(app, &label, &query, s.browser_args.as_deref())
        .title(window_title(&spec.title))
        .inner_size(w, h)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .decorations(false)
        .resizable(true)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(spec.on_top)
        .shadow(true)
        .build();
    let win = match built {
        Ok(w) => w,
        Err(e) => {
            s.map().remove(&label);
            return Err(internal(e));
        }
    };
    match spec.saved.and_then(|v| Some((v.x?, v.y?))) {
        Some((x, y)) if on_some_monitor(app, x, y) => {
            let _ = win.set_position(Position::Physical(PhysicalPosition::new(x as i32, y as i32)));
        }
        _ => auto_place(app, &win, spec.near, open_count),
    }
    // 화면이 끝내 준비되지 않아도 창은 보이게 한다.
    let fallback = win.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        if !fallback.is_visible().unwrap_or(true) {
            let _ = fallback.show();
        }
    });
    Ok(win)
}

/// 화면이 다 그려졌다: 보이고, 새로 만든 것이면 포커스를 준다.
pub fn ready(window: &WebviewWindow) {
    let st = state(window.app_handle());
    let focus = st.as_ref().and_then(|st| st.stickies.map().get_mut(window.label()).map(|e| std::mem::take(&mut e.focus)));
    let _ = window.show();
    if focus == Some(true) {
        let _ = window.set_focus();
    }
}

/// 빈 스티커를 하나 띄운다. `from` 이 스티커면 그 옆에 같은 색으로.
pub async fn open_new(app: &AppHandle, color: Option<StickyColor>, from: Option<&WebviewWindow>) -> Result<()> {
    let st = state(app).ok_or_else(|| internal("앱 상태가 없습니다."))?;
    let _ops = st.stickies.ops.lock().await;
    let near = from.filter(|w| is_sticky(w.label()));
    spawn(
        app,
        &st,
        Spec { memo_id: None, color: color.unwrap_or_default(), on_top: false, title: String::new(), saved: None, near, focus: true },
    )?;
    Ok(())
}

/// 있는 메모를 스티커로 띄운다. 이미 떠 있으면 앞으로 가져온다.
pub async fn open_memo(app: &AppHandle, memo_id: i64) -> Result<()> {
    let st = state(app).ok_or_else(|| internal("앱 상태가 없습니다."))?;
    let _ops = st.stickies.ops.lock().await;
    let v = st.core.call("sticky.open", json!({ "memoId": memo_id })).await?;
    let sticky: Sticky = serde_json::from_value(v).map_err(internal)?;
    if let Some(win) = st.stickies.label_of(memo_id).and_then(|l| windows::get(app, &l)) {
        windows::present(&win);
        return Ok(());
    }
    spawn(
        app,
        &st,
        Spec {
            memo_id: Some(memo_id),
            color: sticky.color,
            on_top: sticky.on_top,
            title: sticky.title.clone(),
            saved: Some(&sticky),
            near: None,
            focus: true,
        },
    )?;
    Ok(())
}

/// 창의 지금 자리(물리)와 크기(논리). 최소화되었거나 화면 밖으로 치워진 때는 None.
fn bounds(win: &WebviewWindow) -> Option<(i64, i64, i64, i64)> {
    if win.is_minimized().unwrap_or(false) {
        return None;
    }
    let pos = win.outer_position().ok()?;
    let size = win.inner_size().ok()?;
    let scale = win.scale_factor().ok()?;
    // Windows 는 최소화한 창을 (-32000, -32000) 으로 보낸다.
    if pos.x <= -30000 || pos.y <= -30000 {
        return None;
    }
    Some((pos.x as i64, pos.y as i64, (size.width as f64 / scale).round() as i64, (size.height as f64 / scale).round() as i64))
}

fn bounds_json(b: Option<(i64, i64, i64, i64)>) -> Value {
    match b {
        Some((x, y, w, h)) => json!({ "x": x, "y": y, "w": w, "h": h }),
        None => json!({}),
    }
}

/// 새 스티커에 처음 글을 적었다: 메모를 만들고 이 창에 잇는다.
pub async fn create_memo(app: &AppHandle, window: &WebviewWindow, args: &Value) -> Result<Value> {
    let st = state(app).ok_or_else(|| internal("앱 상태가 없습니다."))?;
    let _ops = st.stickies.ops.lock().await;
    if let Some(id) = st.stickies.memo_of(window.label()) {
        return Err(RpcError::invalid(format!("이미 메모({id})가 있는 스티커입니다.")));
    }
    let mut req = bounds_json(bounds(window));
    for key in ["body", "color", "onTop"] {
        if let Some(v) = args.get(key) {
            req[key] = v.clone();
        }
    }
    let memo = st.core.call("sticky.create", req).await?;
    let id = memo.get("id").and_then(Value::as_i64).ok_or_else(|| internal("메모 번호가 없습니다."))?;
    if let Some(e) = st.stickies.map().get_mut(window.label()) {
        e.memo_id = Some(id);
    }
    drop(_ops);
    schedule_reconcile(app); // 창 제목을 맞춘다.
    Ok(memo)
}

/// 이 스티커 창을 닫는다. 메모는 남고, 다음에 열면 같은 색·자리로 뜬다.
pub async fn close(app: &AppHandle, window: &WebviewWindow) -> Result<()> {
    let st = state(app).ok_or_else(|| internal("앱 상태가 없습니다."))?;
    let _ops = st.stickies.ops.lock().await;
    if let Some(id) = st.stickies.memo_of(window.label()) {
        let mut req = bounds_json(bounds(window));
        req["memoId"] = json!(id);
        req["open"] = json!(false);
        // 그새 메모를 지웠으면 스티커도 없다: 창만 닫는다.
        if let Err(e) = st.core.call("sticky.update", req).await
            && e.code != jot_core::ErrorCode::NotFound
        {
            return Err(e);
        }
    }
    st.stickies.map().remove(window.label());
    window.destroy().map_err(internal)
}

pub async fn set_on_top(app: &AppHandle, window: &WebviewWindow, on_top: bool) -> Result<()> {
    window.set_always_on_top(on_top).map_err(internal)?;
    let st = state(app).ok_or_else(|| internal("앱 상태가 없습니다."))?;
    if let Some(id) = st.stickies.memo_of(window.label()) {
        st.core.call("sticky.update", json!({ "memoId": id, "onTop": on_top })).await?;
    }
    Ok(())
}

/// 창을 옮기거나 크기를 바꿨다(메인 스레드). 움직임이 멈추고 0.5초 뒤 자리를 저장한다.
pub fn bounds_changed(app: &AppHandle, label: &str) {
    let Some(st) = state(app) else { return };
    let seq = {
        let mut map = st.stickies.map();
        let Some(e) = map.get_mut(label) else { return };
        if e.memo_id.is_none() {
            return;
        }
        e.bounds_gen += 1;
        e.bounds_gen
    };
    let app = app.clone();
    let label = label.to_string();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let memo_id = match st.stickies.map().get(&label) {
            Some(e) if e.bounds_gen == seq => e.memo_id,
            _ => None,
        };
        let (Some(id), Some(win)) = (memo_id, windows::get(&app, &label)) else { return };
        let Some(b) = bounds(&win) else { return };
        let mut req = bounds_json(Some(b));
        req["memoId"] = json!(id);
        let _ = st.core.call("sticky.update", req).await;
    });
}

/// 창이 없어졌다(앱 종료 등).
pub fn forget(app: &AppHandle, label: &str) {
    if let Some(st) = state(app) {
        st.stickies.map().remove(label);
    }
}

/// 떠 있는 스티커를 모두 앞으로 가져온다(트레이 메뉴).
pub fn bring_all_front(app: &AppHandle) {
    let Some(st) = state(app) else { return };
    let labels: Vec<String> = st.stickies.map().keys().cloned().collect();
    for l in labels {
        if let Some(w) = windows::get(app, &l) {
            windows::present(&w);
        }
    }
}

/// 곧 `reconcile` 을 한 번 돌린다. 이미 기다리는 것이 있으면 그것으로 갈음한다.
pub fn schedule_reconcile(app: &AppHandle) {
    let Some(st) = state(app) else { return };
    if st.stickies.reconcile_queued.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = reconcile(&app, &st).await {
            eprintln!("[jot] 스티커 창 맞추기 실패: {e}");
        }
    });
}

/// 창을 DB 에 맞춘다: 떠 있어야 할 스티커는 띄우고, 닫았거나 지운 메모의 창은 없애고, 제목을 고친다.
async fn reconcile(app: &AppHandle, st: &Shared) -> Result<()> {
    let _ops = st.stickies.ops.lock().await;
    st.stickies.reconcile_queued.store(false, Ordering::SeqCst);
    let v = st.core.call("sticky.list", json!({ "open": true })).await?;
    let open: Vec<Sticky> = serde_json::from_value(v).map_err(internal)?;
    let by_id: HashMap<i64, &Sticky> = open.iter().map(|s| (s.memo_id, s)).collect();

    let (gone, retitle, mapped): (Vec<String>, Vec<(String, String)>, Vec<i64>) = {
        let mut map = st.stickies.map();
        let mut gone = Vec::new();
        let mut retitle = Vec::new();
        let mut mapped = Vec::new();
        map.retain(|label, e| {
            let Some(id) = e.memo_id else { return true };
            match by_id.get(&id) {
                None => {
                    gone.push(label.clone());
                    false
                }
                Some(s) => {
                    mapped.push(id);
                    if s.title != e.title {
                        e.title = s.title.clone();
                        retitle.push((label.clone(), s.title.clone()));
                    }
                    true
                }
            }
        });
        (gone, retitle, mapped)
    };
    for label in gone {
        if let Some(w) = windows::get(app, &label) {
            let _ = w.destroy();
        }
    }
    for (label, title) in retitle {
        if let Some(w) = windows::get(app, &label) {
            let _ = w.set_title(&window_title(&title));
        }
    }
    for s in open.iter().filter(|s| !mapped.contains(&s.memo_id)) {
        let spec =
            Spec { memo_id: Some(s.memo_id), color: s.color, on_top: s.on_top, title: s.title.clone(), saved: Some(s), near: None, focus: false };
        if let Err(e) = spawn(app, st, spec) {
            eprintln!("[jot] 스티커 창을 만들지 못함({}): {e}", s.memo_id);
        }
    }
    Ok(())
}

/// E2E: 떠 있는 스티커 창들.
pub fn list(app: &AppHandle) -> Value {
    let Some(st) = state(app) else { return json!([]) };
    let map = st.stickies.map();
    let mut items: Vec<Value> = map.iter().map(|(l, e)| json!({ "label": l, "memoId": e.memo_id })).collect();
    items.sort_by(|a, b| a["label"].as_str().cmp(&b["label"].as_str()));
    json!(items)
}
