use crate::{quit, shortcuts, stickies, windows};
use jot_core::types::Shortcuts;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Runtime};

pub fn create(app: &AppHandle) -> tauri::Result<TrayIcon> {
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "capture", "새 메모", true, None::<&str>)?,
            &MenuItem::with_id(app, "sticky-new", "새 스티커 메모", true, None::<&str>)?,
            &MenuItem::with_id(app, "sticky-front", "스티커 메모 모두 앞으로", true, None::<&str>)?,
            &MenuItem::with_id(app, "search", "검색", true, None::<&str>)?,
            &MenuItem::with_id(app, "main", "메모 목록 열기", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "일단적어 종료", true, None::<&str>)?,
        ],
    )?;
    let mac = cfg!(target_os = "macos");
    let builder = TrayIconBuilder::with_id("main");
    // macOS 메뉴 막대는 검정 템플릿(밝기에 맞춰 시스템이 다시 칠한다), Windows 는 색 아이콘.
    let builder = if mac {
        builder.icon_templated(Image::from_bytes(include_bytes!("../../resources/trayTemplate.png"))?)
    } else {
        builder.icon(Image::from_bytes(include_bytes!("../../resources/tray.png"))?)
    };
    builder
        .tooltip("일단적어")
        .menu(&menu)
        // Windows: 아이콘을 누르면 메모 목록을 연다(오른쪽 단추는 메뉴).
        .show_menu_on_left_click(mac)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "capture" => windows::open_capture(app, None),
            "search" => windows::open_search(app),
            "sticky-new" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = stickies::open_new(&app, None, None).await {
                        eprintln!("[jot] 새 스티커를 띄우지 못함: {e}");
                    }
                });
            }
            "sticky-front" => stickies::bring_all_front(app),
            "main" => windows::show_main(app, None, None, None),
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if cfg!(target_os = "macos") {
                return;
            }
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                windows::show_main(tray.app_handle(), None, None, None);
            }
        })
        .build(app)
}

pub fn update_tooltip<R: Runtime>(app: &AppHandle<R>, sc: &Shortcuts) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(format!(
            "일단적어 — 새 메모 {} · 검색 {}",
            shortcuts::display(&sc.capture),
            shortcuts::display(&sc.search)
        )));
    }
}
