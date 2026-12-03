//! 전역 단축키. 설정에는 Electron 시절과 같은 형식(Control+Alt+N)으로 저장하고, 등록할 때만 바꾼다.

use crate::windows;
use jot_core::types::Shortcuts;
use serde::Serialize;
use tauri::{AppHandle, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ShortcutEntry {
    pub accelerator: String,
    pub registered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ShortcutStatus {
    pub capture: ShortcutEntry,
    pub search: ShortcutEntry,
}

/// 화면이 쓰는 단축키 문자열을 global-hotkey 가 읽는 형식으로.
pub fn to_hotkey(acc: &str) -> String {
    acc.split('+')
        .map(|k| match k {
            "Meta" => "Super",
            "AltGr" => "Alt",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn register<R: Runtime>(app: &AppHandle<R>, accelerator: &str, capture: bool) -> ShortcutEntry {
    let fail = |error: &str| ShortcutEntry { accelerator: accelerator.to_string(), registered: false, error: Some(error.to_string()) };
    let Ok(shortcut) = to_hotkey(accelerator).parse::<Shortcut>() else {
        return fail("단축키 형식을 읽을 수 없습니다.");
    };
    let result = app.global_shortcut().on_shortcut(shortcut, move |app, _, event| {
        if event.state != ShortcutState::Pressed {
            return;
        }
        if capture {
            windows::open_capture(app, None);
        } else {
            windows::open_search(app);
        }
    });
    match result {
        Ok(()) => ShortcutEntry { accelerator: accelerator.to_string(), registered: true, error: None },
        Err(_) => fail("다른 프로그램이 이미 쓰고 있는 단축키입니다."),
    }
}

/// 등록된 것을 모두 풀고 설정대로 다시 건다.
pub fn apply<R: Runtime>(app: &AppHandle<R>, shortcuts: &Shortcuts) -> ShortcutStatus {
    let _ = app.global_shortcut().unregister_all();
    let status = ShortcutStatus { capture: register(app, &shortcuts.capture, true), search: register(app, &shortcuts.search, false) };
    for (name, st) in [("capture", &status.capture), ("search", &status.search)] {
        if !st.registered {
            eprintln!("[jot] 단축키 등록 실패({name} {}): {}", st.accelerator, st.error.as_deref().unwrap_or(""));
        }
    }
    status
}

/// 트레이 안내에 보일 단축키(Control → Ctrl, Super → Win).
pub fn display(acc: &str) -> String {
    acc.split('+')
        .map(|k| match k {
            "Control" | "CommandOrControl" | "CmdOrCtrl" => "Ctrl",
            "Super" | "Meta" => "Win",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_renderer_accelerators() {
        for acc in ["Control+Alt+N", "Control+Alt+Shift+J", "Super+Shift+num1", "Alt+F4", "F5", "Control+Up", "Meta+AltGr+K", "Control+`"] {
            assert!(to_hotkey(acc).parse::<Shortcut>().is_ok(), "{acc}");
        }
        assert_eq!(display("Control+Alt+N"), "Ctrl+Alt+N");
    }
}
