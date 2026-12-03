//! 일단적어 데스크톱 앱(Tauri): 창, 트레이, 전역 단축키, 화면과의 통로(rpc·shell).
//! 데이터 동작은 모두 jot-core 가 한다.

mod shortcuts;
mod tray;
mod windows;

use jot_core::text::date_local;
use jot_core::types::{CoreEvent, Settings};
use jot_core::{to_response, Core, CoreOptions, ErrorCode, RpcError};
use serde_json::{json, Value};
use shortcuts::ShortcutStatus;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime, State, WebviewWindow, Window, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

pub struct AppState {
    core: Arc<Core>,
    quitting: AtomicBool,
    shortcuts: Mutex<ShortcutStatus>,
    /// E2E 테스트 모드(JOT_E2E=1): 검색창이 포커스를 잃어도 숨기지 않고, 외부 링크는 열지 않고 기록한다.
    e2e: bool,
    opened: Mutex<Vec<String>>,
}

type Shared = Arc<AppState>;

fn log(msg: &str) {
    eprintln!("[jot] {msg}");
}

/// 데이터 위치: %APPDATA%\JotItDown\data (테스트·개발에서는 JOT_DATA_DIR 로 바꾼다)
fn data_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    let base = match std::env::var_os("JOT_DATA_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => app.path().data_dir()?.join("JotItDown"),
    };
    Ok(base.join("data"))
}

pub(crate) fn quit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(state) = app.try_state::<Shared>() {
        state.quitting.store(true, Ordering::SeqCst);
    }
    app.exit(0);
}

fn apply_settings<R: Runtime>(app: &AppHandle<R>, settings: &Settings) {
    let status = shortcuts::apply(app, &settings.shortcuts);
    if let Some(state) = app.try_state::<Shared>() {
        *state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }
    tray::update_tooltip(app, &settings.shortcuts);
    apply_login_item(app, settings);
}

#[allow(unused_variables)]
fn apply_login_item<R: Runtime>(app: &AppHandle<R>, settings: &Settings) {
    // 설치·압축 해제한 배포본에서만(개발 빌드는 시작 프로그램에 넣지 않는다).
    #[cfg(all(windows, not(debug_assertions)))]
    {
        use tauri_plugin_autostart::ManagerExt;
        let launcher = app.autolaunch();
        let enabled = launcher.is_enabled().unwrap_or(false);
        let r = match (settings.launch_at_login, enabled) {
            (true, false) => launcher.enable(),
            (false, true) => launcher.disable(),
            _ => Ok(()),
        };
        if let Err(e) = r {
            log(&format!("시작 프로그램 설정 실패: {e}"));
        }
    }
}

fn setup(app: &mut tauri::App, start_hidden: bool, e2e: bool) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let mut opts = CoreOptions::new(data_dir(&handle)?);
    opts.version = handle.package_info().version.to_string();
    opts.log = Some(Arc::new(log));
    let core = Arc::new(Core::open(opts).map_err(|e| format!("데이터를 열 수 없습니다: {e}"))?);

    let state: Shared = Arc::new(AppState {
        core: core.clone(),
        quitting: AtomicBool::new(false),
        shortcuts: Mutex::new(ShortcutStatus::default()),
        e2e,
        opened: Mutex::new(Vec::new()),
    });
    app.manage(state);

    // E2E: WebView2 원격 디버깅 포트를 열어 Playwright 가 창마다 붙을 수 있게 한다.
    let browser_args = e2e.then(|| {
        let port = std::env::var("JOT_CDP_PORT").unwrap_or_else(|_| "9222".into());
        format!("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}")
    });
    windows::create_all(&handle, browser_args.as_deref())?;

    let events = handle.clone();
    core.on(move |e| {
        let _ = events.emit("core-event", e);
        if let CoreEvent::SettingsChanged { settings } = e {
            apply_settings(&events, settings);
        }
    });

    tray::create(&handle)?;
    apply_settings(&handle, &core.settings());
    tauri::async_runtime::spawn(core.worker.clone().run());

    if !start_hidden {
        windows::show_main(&handle, None, None, None);
    }
    Ok(())
}

fn on_window_event<R: Runtime>(win: &Window<R>, event: &WindowEvent) {
    let app = win.app_handle();
    let Some(state) = app.try_state::<Shared>() else { return };
    if state.quitting.load(Ordering::SeqCst) {
        return;
    }
    match event {
        // 창을 닫아도 트레이에서 계속 실행한다(단축키가 살아 있도록).
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if win.label() == windows::CAPTURE {
                // 닫기(Alt+F4 포함)는 화면에 알려 초안을 먼저 저장하게 한 뒤 숨긴다.
                windows::signal(app, windows::CAPTURE, json!({ "type": "capture-close-requested" }));
            } else {
                let _ = win.hide();
            }
        }
        WindowEvent::Focused(false) if win.label() == windows::SEARCH && !state.e2e => {
            let _ = win.hide();
        }
        _ => {}
    }
}

/// 화면의 데이터 요청. 응답은 { ok, value | error } 그대로 넘기고 화면 쪽에서 푼다.
#[tauri::command]
async fn rpc(state: State<'_, Shared>, method: String, args: Option<Value>) -> Result<Value, ()> {
    let r = state.core.dispatch(&method, &args.unwrap_or(Value::Null)).await;
    if let Err(e) = &r
        && e.code == ErrorCode::Internal
    {
        log(&format!("요청 실패({method}): {e}"));
    }
    Ok(to_response(r))
}

/// 창(셸)에 요청하는 동작.
#[tauri::command]
async fn shell(app: AppHandle, window: WebviewWindow, state: State<'_, Shared>, action: String, args: Option<Value>) -> Result<Value, ()> {
    let args = args.unwrap_or_else(|| json!({}));
    let r = shell_action(&app, &window, &state, &action, &args).await;
    if let Err(e) = &r {
        log(&format!("동작 실패({action}): {e}"));
    }
    Ok(to_response(r))
}

fn opt_string(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_string)
}

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::internal(e.to_string())
}

async fn shell_action(app: &AppHandle, window: &WebviewWindow, state: &Shared, action: &str, args: &Value) -> jot_core::Result<Value> {
    match action {
        "hide" => windows::hide(window),
        "openCapture" => windows::open_capture(app, opt_string(args, "draftId")),
        "openSearch" => windows::open_search(app),
        "openMain" => {
            let view = opt_string(args, "view").filter(|v| matches!(v.as_str(), "drafts" | "settings" | "help"));
            if window.label() != windows::MAIN {
                windows::hide(window);
            }
            windows::show_main(app, args.get("memoId").and_then(Value::as_i64), opt_string(args, "query"), view);
        }
        "exportMarkdown" => return export_markdown(app, window, state, args.get("mode").and_then(Value::as_str) == Some("folder")).await,
        "shortcutStatus" => {
            let status = state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone();
            return serde_json::to_value(status).map_err(internal);
        }
        "openDataDir" => {
            app.opener().open_path(state.core.data_dir.to_string_lossy(), None::<&str>).map_err(internal)?;
        }
        "openExternal" => {
            let url = opt_string(args, "url").unwrap_or_default();
            let lower = url.to_ascii_lowercase();
            if !(lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("mailto:")) {
                return Err(RpcError::internal("http, https, mailto 주소만 열 수 있습니다."));
            }
            if state.e2e {
                state.opened.lock().unwrap_or_else(|e| e.into_inner()).push(url);
            } else {
                app.opener().open_url(url, None::<&str>).map_err(internal)?;
            }
        }
        "quit" => quit(app),
        _ => return Err(RpcError::internal(format!("알 수 없는 동작: {action}"))),
    }
    Ok(Value::Null)
}

async fn export_markdown(app: &AppHandle, window: &WebviewWindow, state: &Shared, folder: bool) -> jot_core::Result<Value> {
    let date = date_local(chrono_now());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_parent(window);
    if let Ok(docs) = app.path().document_dir() {
        dialog = dialog.set_directory(docs);
    }
    if folder {
        dialog.set_title("메모별 파일을 만들 폴더 선택").pick_folder(move |p| {
            let _ = tx.send(p);
        });
    } else {
        dialog
            .set_title("Markdown 파일로 내보내기")
            .set_file_name(format!("일단적어-{date}.md"))
            .add_filter("Markdown", &["md"])
            .save_file(move |p| {
                let _ = tx.send(p);
            });
    }
    let Some(picked) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else { return Ok(Value::Null) };
    let path = if folder { picked.join(format!("일단적어-{date}")) } else { picked };
    let result = state
        .core
        .call("export.markdown", json!({ "mode": if folder { "folder" } else { "single" }, "path": path.to_string_lossy() }))
        .await?;
    if let Some(p) = result.get("path").and_then(Value::as_str) {
        let _ = app.opener().reveal_item_in_dir(p);
    }
    Ok(result)
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// E2E 테스트 전용 통로(JOT_E2E=1 일 때만 동작).
#[tauri::command]
async fn e2e_hook(app: AppHandle, state: State<'_, Shared>, action: String, args: Option<Value>) -> Result<Value, String> {
    if !state.e2e {
        return Err("E2E 모드가 아닙니다.".into());
    }
    let args = args.unwrap_or_else(|| json!({}));
    let view = opt_string(&args, "view").unwrap_or_default();
    Ok(match action.as_str() {
        "openCapture" => {
            windows::open_capture(&app, opt_string(&args, "draftId"));
            Value::Null
        }
        "openSearch" => {
            windows::open_search(&app);
            Value::Null
        }
        "showMain" => {
            windows::show_main(&app, args.get("memoId").and_then(Value::as_i64), None, None);
            Value::Null
        }
        "shortcutStatus" => serde_json::to_value(state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone()).unwrap_or_default(),
        "visible" => json!(windows::get(&app, &view).is_some_and(|w| w.is_visible().unwrap_or(false))),
        "close" => {
            if let Some(w) = windows::get(&app, &view) {
                w.close().map_err(|e| e.to_string())?;
            }
            Value::Null
        }
        "opened" => json!(*state.opened.lock().unwrap_or_else(|e| e.into_inner())),
        "quit" => {
            quit(&app);
            Value::Null
        }
        other => return Err(format!("알 수 없는 E2E 동작: {other}")),
    })
}

pub fn run() {
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let e2e = std::env::var("JOT_E2E").as_deref() == Ok("1");

    // 이미 실행 중이면 그 앱의 메모 목록을 띄우고 끝낸다.
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| windows::show_main(app, None, None, None)))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init());
    #[cfg(windows)]
    {
        builder = builder.plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])));
    }
    let app = builder
        .invoke_handler(tauri::generate_handler![rpc, shell, e2e_hook])
        .setup(move |app| setup(app, start_hidden, e2e))
        .on_window_event(on_window_event)
        .build(tauri::generate_context!())
        .expect("일단적어를 시작하지 못했습니다");

    app.run(|app, event| match event {
        // 창을 모두 닫아도(숨겨도) 트레이에서 계속 실행한다. 종료는 트레이·화면의 '종료'로만.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<Shared>() {
                let core = state.core.clone();
                tauri::async_runtime::block_on(async move { core.close().await });
            }
        }
        _ => {}
    });
}
