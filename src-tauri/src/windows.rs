//! 창 세 개를 미리 만들어 숨겨 둔다: 단축키를 누르면 바로 보이도록.
//! - capture: 빈 입력창(테두리 없음, 항상 위)
//! - search: 검색 팔레트(포커스를 잃으면 숨김)
//! - main: 최근 메모·편집·설정
//!
//! 스티커 메모 창은 그때그때 만든다(stickies.rs).

use serde_json::{json, Value};
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Emitter, EventTarget, Manager, PhysicalPosition, PhysicalSize, Runtime, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tauri_plugin_opener::OpenerExt;

pub const MAIN: &str = "main";
pub const CAPTURE: &str = "capture";
pub const SEARCH: &str = "search";

fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

/// 앱 자신의 화면 주소인지(개발 서버 또는 내장 화면).
pub fn is_own_url(url: &Url) -> bool {
    match url.scheme() {
        "tauri" => true,
        "http" | "https" => {
            let host = url.host_str().unwrap_or("");
            host == "tauri.localhost" || (cfg!(debug_assertions) && (host == "localhost" || host == "127.0.0.1"))
        }
        _ => false,
    }
}

fn open_outside<R: Runtime>(app: &AppHandle<R>, url: &Url) {
    if matches!(url.scheme(), "http" | "https") {
        let _ = app.opener().open_url(url.as_str(), None::<&str>);
    }
}

struct Spec {
    label: &'static str,
    title: &'static str,
    size: (f64, f64),
    min: (f64, f64),
    palette: bool,
}

/// 앱 화면 창의 공통 설정: 주소, 숨긴 채 만들기, 링크는 기본 브라우저로.
/// `browser_args` 는 모든 창이 같아야 한다(WebView2 는 한 환경을 함께 쓴다).
pub fn builder<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    label: &str,
    query: &str,
    browser_args: Option<&str>,
) -> WebviewWindowBuilder<'a, R, AppHandle<R>> {
    let url = format!("index.html?{query}&platform={}", platform());
    let nav_app = app.clone();
    let new_app = app.clone();
    let mut b = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
        .visible(false)
        .focused(false)
        // 글을 끌어다 놓는 HTML 기본 동작을 살린다(파일 놓기는 쓰지 않는다).
        .disable_drag_drop_handler()
        // 배포본에서는 새로고침(F5·Ctrl+R)·인쇄 같은 브라우저 단축키와 자동 완성 제안을 끈다.
        .browser_accelerator_keys(cfg!(debug_assertions))
        .general_autofill_enabled(false)
        // 앱 화면 밖으로 이동하거나 새 창을 여는 것을 막고, 링크는 기본 브라우저로 연다.
        .on_navigation(move |url| {
            if is_own_url(url) {
                return true;
            }
            open_outside(&nav_app, url);
            false
        })
        .on_new_window(move |url, _| {
            open_outside(&new_app, &url);
            NewWindowResponse::Deny
        });
    if let Some(args) = browser_args {
        b = b.additional_browser_args(args);
    }
    b
}

fn create<R: Runtime>(app: &AppHandle<R>, spec: Spec, browser_args: Option<&str>) -> tauri::Result<WebviewWindow<R>> {
    let mut b = builder(app, spec.label, &format!("view={}", spec.label), browser_args)
        .title(spec.title)
        .inner_size(spec.size.0, spec.size.1)
        .min_inner_size(spec.min.0, spec.min.1);
    if spec.palette {
        b = b
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .maximizable(false)
            .minimizable(false)
            .center();
    } else {
        b = b.center();
    }
    b.build()
}

/// 세 창을 만든다. `browser_args` 는 E2E 에서 WebView2 원격 디버깅 포트를 열 때만 쓴다.
pub fn create_all<R: Runtime>(app: &AppHandle<R>, browser_args: Option<&str>) -> tauri::Result<()> {
    create(app, Spec { label: MAIN, title: "일단적어", size: (1120.0, 740.0), min: (760.0, 480.0), palette: false }, browser_args)?;
    create(app, Spec { label: CAPTURE, title: "새 메모", size: (620.0, 360.0), min: (420.0, 220.0), palette: true }, browser_args)?;
    create(app, Spec { label: SEARCH, title: "검색", size: (700.0, 500.0), min: (480.0, 300.0), palette: true }, browser_args)?;
    Ok(())
}

pub fn get<R: Runtime>(app: &AppHandle<R>, label: &str) -> Option<WebviewWindow<R>> {
    app.get_webview_window(label)
}

/// 창 하나에만 신호를 보낸다(화면은 자기 창으로 온 window-signal 만 듣는다).
pub fn signal<R: Runtime>(app: &AppHandle<R>, label: &str, payload: Value) {
    let _ = app.emit_to(EventTarget::webview_window(label), "window-signal", payload);
}

/// 마우스가 있는 화면의 위쪽 가운데에 둔다.
fn place<R: Runtime>(app: &AppHandle<R>, win: &WebviewWindow<R>, top_ratio: f64) {
    let Ok(cursor) = app.cursor_position() else { return };
    let Ok(Some(monitor)) = app.monitor_from_point(cursor.x, cursor.y) else { return };
    let area = monitor.work_area();
    let (Ok(size), Ok(win_scale)) = (win.outer_size(), win.scale_factor()) else { return };
    // 창 크기를 그 모니터의 배율로 다시 잰다(배율이 다른 모니터로 옮길 때).
    let ratio = monitor.scale_factor() / win_scale;
    let margin = (40.0 * monitor.scale_factor()) as i64;
    let (aw, ah) = (area.size.width as i64, area.size.height as i64);
    let w = ((size.width as f64 * ratio) as i64).min(aw - margin).max(1);
    let h = ((size.height as f64 * ratio) as i64).min(ah - margin).max(1);
    let x = area.position.x as i64 + (aw - w) / 2;
    let top = (20.0 * monitor.scale_factor()) as i64;
    let y = area.position.y as i64 + top.max(((ah - h) as f64 * top_ratio) as i64);
    let _ = win.set_position(PhysicalPosition::new(x as i32, y as i32));
    if ratio != 1.0 || w != size.width as i64 || h != size.height as i64 {
        let _ = win.set_size(PhysicalSize::new(w as u32, h as u32));
    }
}

pub fn present<R: Runtime>(win: &WebviewWindow<R>) {
    if win.is_minimized().unwrap_or(false) {
        let _ = win.unminimize();
    }
    let _ = win.show();
    let _ = win.set_focus();
}

/// 새 메모. 숨겨져 있었으면 빈 입력창으로, 이미 떠 있으면 쓰던 내용 그대로 앞으로 가져온다.
pub fn open_capture<R: Runtime>(app: &AppHandle<R>, draft_id: Option<String>) {
    let Some(win) = get(app, CAPTURE) else { return };
    let fresh = !win.is_visible().unwrap_or(false);
    if fresh {
        place(app, &win, 0.25);
    }
    signal(app, CAPTURE, json!({ "type": "capture-open", "draftId": draft_id, "fresh": fresh }));
    present(&win);
}

pub fn open_search<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = get(app, SEARCH) else { return };
    if !win.is_visible().unwrap_or(false) {
        place(app, &win, 0.2);
    }
    signal(app, SEARCH, json!({ "type": "search-open" }));
    present(&win);
}

/// 메모 목록 창. memoId·query·view 로 열 곳을 알려 준다.
pub fn show_main<R: Runtime>(app: &AppHandle<R>, memo_id: Option<i64>, query: Option<String>, view: Option<String>) {
    let Some(win) = get(app, MAIN) else { return };
    signal(app, MAIN, json!({ "type": "main-open", "memoId": memo_id, "query": query, "view": view }));
    present(&win);
}

pub fn hide<R: Runtime>(win: &WebviewWindow<R>) {
    // 숨기면 Windows 가 바로 아래 창(원래 쓰던 앱)에 포커스를 돌려준다.
    if win.label() == MAIN || win.is_visible().unwrap_or(false) {
        let _ = win.hide();
    }
}
