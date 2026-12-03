//! tests/core/memos.test.ts — 입력과 저장 / 태그와 제목 / 설정

mod common;

use common::*;
use jot_core::ErrorCode;
use serde_json::{json, Value};

fn items(list: &Value) -> &Value {
    &list["items"]
}

// ---- 입력과 저장 ----

/// 공백·줄바꿈뿐인 입력은 저장하지 않는다
#[tokio::test]
async fn blank_input_is_not_saved() {
    let core = make_default_core();
    for body in ["", "   ", "\n\n\t", "\u{3000} \n", "\u{200B}\n"] {
        let e = core.err("memo.create", json!({ "body": body })).await;
        assert_eq!(e.code, ErrorCode::Empty, "{body:?}");
    }
    assert_eq!(core.ok("memo.list", json!({})).await["total"], 0);
}

/// 여러 문단을 그대로 저장하고 생성·수정 시각을 남긴다
#[tokio::test]
async fn keeps_paragraphs_and_records_times() {
    let clock = TestClock::new();
    let core = make_core(Opts { now: Some(clock.now()), ..Default::default() });
    let body = "첫 문단 첫 줄\r\n둘째 줄\r\n\r\n  들여쓴 둘째 문단\n";
    let m = core.ok("memo.create", json!({ "body": body })).await;
    assert_eq!(m["body"], "첫 문단 첫 줄\n둘째 줄\n\n  들여쓴 둘째 문단");
    assert_eq!(m["createdAt"], clock.t());
    assert_eq!(m["updatedAt"], clock.t());

    clock.tick(60_000);
    let same = core.ok("memo.update", json!({ "id": id(&m), "body": m["body"] })).await;
    assert_eq!(same["revision"], 1);
    assert_eq!(same["updatedAt"], m["createdAt"]);

    let edited = core.ok("memo.update", json!({ "id": id(&m), "body": format!("{}\n추가", m["body"].as_str().unwrap()) })).await;
    assert_eq!(edited["revision"], 2);
    assert_eq!(edited["createdAt"], m["createdAt"]);
    assert_eq!(edited["updatedAt"], clock.t());
    assert_eq!(core.err("memo.update", json!({ "id": id(&m), "body": "  " })).await.code, ErrorCode::Empty);
}

/// 저장 직후 최근 목록에 나타나고, 삭제는 되돌릴 수 있다
#[tokio::test]
async fn appears_in_recent_list_and_delete_is_undoable() {
    let core = make_default_core();
    let a = core.ok("memo.create", json!({ "body": "하나" })).await;
    let b = core.ok("memo.create", json!({ "body": "둘" })).await;
    let list = core.ok("memo.list", json!({})).await;
    assert_eq!(ids(items(&list)), vec![id(&b), id(&a)]);
    core.ok("memo.delete", json!({ "id": id(&a) })).await;
    assert_eq!(ids(items(&core.ok("memo.list", json!({})).await)), vec![id(&b)]);
    assert_eq!(core.ok("memo.get", json!({ "id": id(&a) })).await, Value::Null);
    core.ok("memo.restore", json!({ "id": id(&a) })).await;
    assert_eq!(core.ok("memo.list", json!({})).await["total"], 2);
}

/// 초안: 저장·목록·복구, 빈 내용이면 지우고, 메모로 저장하면 사라진다
#[tokio::test]
async fn drafts_save_list_restore_and_clear() {
    let core = make_default_core();
    assert_match(
        &core.ok("draft.save", json!({ "id": "d1", "body": "쓰다 만 생각" })).await,
        json!({ "id": "d1", "body": "쓰다 만 생각" }),
    );
    core.ok("draft.save", json!({ "id": "d1", "body": "쓰다 만 생각 더" })).await;
    core.ok("draft.save", json!({ "id": "d2", "body": "   " })).await;
    let list = core.ok("draft.list", json!({})).await;
    let draft_ids: Vec<&str> = list.as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap()).collect();
    assert_eq!(draft_ids, vec!["d1"]);
    assert_eq!(core.ok("draft.get", json!({ "id": "d1" })).await["body"], "쓰다 만 생각 더");

    core.ok("draft.save", json!({ "id": "d1", "body": "" })).await;
    assert_eq!(core.ok("draft.list", json!({})).await, json!([]));

    core.ok("draft.save", json!({ "id": "d3", "body": "완성할 초안" })).await;
    core.ok("memo.create", json!({ "body": "완성할 초안 끝", "draftId": "d3" })).await;
    assert_eq!(core.ok("draft.list", json!({})).await, json!([]));
    assert_eq!(core.err("draft.save", json!({ "id": "../x", "body": "a" })).await.code, ErrorCode::Invalid);
}

/// 다시 열어도 메모·초안이 남아 있고, 지운 메모는 완전히 정리된다
#[tokio::test]
async fn reopening_keeps_memos_and_drafts_and_purges_deleted() {
    let dir = temp_dir();
    let data_dir = dir.path().to_path_buf();
    let first = make_core(Opts { data_dir: Some(data_dir.clone()), ..Default::default() });
    let keep = first.ok("memo.create", json!({ "body": "재시작 뒤에도 남는 한글 메모\n둘째 줄" })).await;
    let gone = first.ok("memo.create", json!({ "body": "지울 메모" })).await;
    first.ok("memo.delete", json!({ "id": id(&gone) })).await;
    first.ok("draft.save", json!({ "id": "draft-1", "body": "창을 닫았던 초안" })).await;
    first.close().await;
    drop(first);

    let second = make_core(Opts { data_dir: Some(data_dir), ..Default::default() });
    assert_eq!(
        second.ok("memo.get", json!({ "id": id(&keep) })).await["memo"]["body"],
        "재시작 뒤에도 남는 한글 메모\n둘째 줄"
    );
    assert_eq!(second.ok("memo.get", json!({ "id": id(&gone) })).await, Value::Null);
    assert_eq!(second.err("memo.restore", json!({ "id": id(&gone) })).await.code, ErrorCode::NotFound);
    let drafts = second.ok("draft.list", json!({})).await;
    let bodies: Vec<&str> = drafts.as_array().unwrap().iter().map(|d| d["body"].as_str().unwrap()).collect();
    assert_eq!(bodies, vec!["창을 닫았던 초안"]);
    assert_eq!(ids(&second.ok("search", json!({ "query": "한글 메모" })).await), vec![id(&keep)]);
}

// ---- 태그와 제목 ----

/// 태그를 붙이고 떼고, 태그별로 모아 본다
#[tokio::test]
async fn add_remove_and_filter_by_tag() {
    let core = make_default_core();
    let a = core.ok("memo.create", json!({ "body": "좌석 이야기" })).await;
    let b = core.ok("memo.create", json!({ "body": "장비 이야기" })).await;
    core.ok("memo.addTag", json!({ "id": id(&a), "name": "#좌석 배치" })).await;
    let m = core.ok("memo.addTag", json!({ "id": id(&b), "name": "좌석배치" })).await;
    let names: Vec<&str> = m["tags"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["좌석 배치"]);
    let tag_id = m["tags"][0]["id"].as_i64().unwrap();
    let tags = core.ok("tag.list", json!({})).await;
    assert_eq!(tags, json!([{ "id": tag_id, "name": "좌석 배치", "count": 2 }]));
    let filtered = core.ok("memo.list", json!({ "tagId": tag_id })).await;
    let mut got = ids(items(&filtered));
    got.sort();
    let mut want = vec![id(&a), id(&b)];
    want.sort();
    assert_eq!(got, want);

    core.ok("memo.removeTag", json!({ "id": id(&a), "tagId": tag_id })).await;
    assert_eq!(core.ok("tag.list", json!({})).await[0]["count"], 1);
    assert_eq!(ids(&core.ok("search", json!({ "query": "이야기", "tagId": tag_id })).await), vec![id(&b)]);
}

/// 사용자가 정한 제목을 저장한다
#[tokio::test]
async fn saves_user_title() {
    let core = make_default_core();
    let m = core.ok("memo.create", json!({ "body": "본문" })).await;
    let t = core.ok("memo.setTitle", json!({ "id": id(&m), "title": "  내 제목\n " })).await;
    assert_match(&t, json!({ "title": "내 제목", "titleSource": "user" }));
    let cleared = core.ok("memo.setTitle", json!({ "id": id(&m), "title": "" })).await;
    assert_match(&cleared, json!({ "title": null, "titleSource": "user" }));
}

// ---- 설정 ----

/// Ollama 주소를 정리하고, 잘못된 단축키를 거른다
#[tokio::test]
async fn normalizes_ollama_url_and_rejects_bad_shortcuts() {
    let core = make_default_core();
    let s = core.ok("settings.update", json!({ "ai": { "baseUrl": "mac-studio.local:11434/" } })).await;
    assert_eq!(s["ai"]["baseUrl"], "http://mac-studio.local:11434");
    assert_eq!(core.err("settings.update", json!({ "shortcuts": { "capture": "N" } })).await.code, ErrorCode::Invalid);
    assert_eq!(
        core.err("settings.update", json!({ "shortcuts": { "capture": "Control+Alt+F", "search": "Control+Alt+F" } }))
            .await
            .code,
        ErrorCode::Invalid
    );
    assert_eq!(
        core.ok("settings.update", json!({ "shortcuts": { "capture": "Control+Shift+M" } })).await["shortcuts"]["capture"],
        "Control+Shift+M"
    );
}
