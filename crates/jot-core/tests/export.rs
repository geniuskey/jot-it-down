//! tests/core/export.test.ts — Markdown 내보내기

mod common;

use common::*;
use jot_core::export::{render_single, safe_file_name};
use jot_core::text::iso_local;
use regex::Regex;
use serde_json::json;

/// 파일 하나에 원문·줄바꿈·메모별 시각·태그를 담는다
#[tokio::test]
async fn single_file_keeps_body_line_breaks_times_and_tags() {
    let clock = TestClock::new();
    let core = make_core(Opts { now: Some(clock.now()), ..Default::default() });
    let a = core.ok("memo.create", json!({ "body": "첫째 메모\n둘째 줄\n\n셋째 문단" })).await;
    clock.tick(3_600_000);
    core.ok("memo.update", json!({ "id": id(&a), "body": "첫째 메모\n둘째 줄\n\n셋째 문단 (고침)" })).await;
    core.ok("memo.addTag", json!({ "id": id(&a), "name": "좌석 배치" })).await;
    let b = core.ok("memo.create", json!({ "body": "# 마크다운 제목처럼 쓴 메모" })).await;

    let dir = temp_dir();
    let out = dir.path().join("내보내기.md");
    let out_str = out.to_str().unwrap();
    let r = core.ok("export.markdown", json!({ "mode": "single", "path": out_str })).await;
    assert_eq!(r, json!({ "path": out_str, "count": 2 }));
    let md = std::fs::read_to_string(&out).unwrap();
    assert!(md.contains("첫째 메모\n둘째 줄\n\n셋째 문단 (고침)"), "{md}");
    assert!(md.contains(&format!("- 작성: {}", iso_local(a["createdAt"].as_i64().unwrap()))), "{md}");
    assert!(md.contains(&format!("- 수정: {}", iso_local(clock.t()))), "{md}");
    assert!(md.contains("- 태그: #좌석_배치"), "{md}");
    assert!(md.contains(&format!("- 번호: {}", id(&b))), "{md}");
    assert!(
        Regex::new(r"- 작성: [0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}[+-][0-9]{2}:[0-9]{2}").unwrap().is_match(&md),
        "{md}"
    );
    assert!(md.find("첫째 메모").unwrap() < md.find("마크다운 제목처럼").unwrap(), "{md}");
}

/// 메모별 파일로 front matter 와 함께 내보낸다
#[tokio::test]
async fn folder_export_writes_one_file_per_memo_with_front_matter() {
    let core = make_default_core();
    let a = core.ok("memo.create", json!({ "body": "좌석: \"맞교환\" / 빈자리?\n다음 줄" })).await;
    core.ok("memo.addTag", json!({ "id": id(&a), "name": "좌석" })).await;
    core.ok("memo.setTitle", json!({ "id": id(&a), "title": "좌석: \"맞교환\"" })).await;
    let tmp = temp_dir();
    let dir = tmp.path().join("out");
    let r = core.ok("export.markdown", json!({ "mode": "folder", "path": dir.to_str().unwrap() })).await;
    assert_eq!(r["count"], 1);
    let files: Vec<String> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2} 0001 좌석 맞교환\.md$").unwrap().is_match(&files[0]), "{}", files[0]);
    let text = std::fs::read_to_string(dir.join(&files[0])).unwrap();
    assert!(text.contains(r#"title: "좌석: \"맞교환\"""#), "{text}");
    assert!(text.contains(r#"tags: ["좌석"]"#), "{text}");
    assert!(text.ends_with("좌석: \"맞교환\" / 빈자리?\n다음 줄\n"), "{text}");
}

/// Windows 에서 못 쓰는 파일 이름을 고친다
#[test]
fn fixes_file_names_windows_cannot_use() {
    assert_eq!(safe_file_name("a<b>c:d\"e/f\\g|h?i*j", 60), "a b c d e f g h i j");
    assert_eq!(safe_file_name("CON", 60), "_CON");
    assert_eq!(safe_file_name("끝에 점...", 60), "끝에 점");
}

/// 빈 목록도 내보낼 수 있다
#[test]
fn empty_list_can_be_exported() {
    assert!(render_single(&[], 0).contains("- 메모 수: 0"));
}
