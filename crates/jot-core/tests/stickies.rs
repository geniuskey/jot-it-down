//! 스티커 메모: 만들기·띄우기·닫기·색·자리, 목록·검색 필터, 삭제와 되돌리기

mod common;

use common::*;
use jot_core::ErrorCode;
use serde_json::{json, Value};

fn sticky_ids(list: &Value) -> Vec<i64> {
    list.as_array().unwrap().iter().map(|s| s["memoId"].as_i64().unwrap()).collect()
}

/// 새 스티커 메모는 메모로 저장되고, 빈 본문은 저장하지 않는다
#[tokio::test]
async fn creates_a_memo_with_sticky_state() {
    let core = make_default_core();
    assert_eq!(core.err("sticky.create", json!({ "body": "  \n" })).await.code, ErrorCode::Empty);
    assert_eq!(core.err("sticky.create", json!({ "body": "a", "color": "orange" })).await.code, ErrorCode::Invalid);
    assert_eq!(core.err("sticky.create", json!({ "body": "a", "x": 1 })).await.code, ErrorCode::Invalid);

    let m = core
        .ok("sticky.create", json!({ "body": "# 우유 사기\n- [ ] 두부", "color": "green", "onTop": true, "x": 100, "y": -20, "w": 300, "h": 260 }))
        .await;
    assert_match(&m, json!({ "body": "# 우유 사기\n- [ ] 두부", "sticky": { "color": "green", "open": true, "onTop": true } }));
    let s = core.ok("sticky.get", json!({ "memoId": id(&m) })).await;
    assert_match(&s, json!({ "x": 100, "y": -20, "w": 300, "h": 260, "title": "우유 사기" }));
    // 메모 목록·검색에 그대로 나온다.
    assert_eq!(ids(&core.ok("search", json!({ "query": "두부" })).await), vec![id(&m)]);
    assert_eq!(core.ok("memo.list", json!({})).await["items"][0]["sticky"]["color"], "green");
}

/// 있는 메모를 띄우고, 닫고, 다시 열면 색과 자리가 남아 있다
#[tokio::test]
async fn open_close_and_reopen_keep_color_and_bounds() {
    let core = make_default_core();
    let m = core.ok("memo.create", json!({ "body": "회의 준비" })).await;
    assert_eq!(m["sticky"], Value::Null);

    let s = core.ok("sticky.open", json!({ "memoId": id(&m) })).await;
    assert_match(&s, json!({ "color": "yellow", "open": true, "onTop": false, "x": null, "w": null, "title": "회의 준비" }));
    core.ok("sticky.update", json!({ "memoId": id(&m), "color": "pink", "x": 10, "y": 20, "w": 50, "h": 9999 })).await;
    let closed = core.ok("sticky.update", json!({ "memoId": id(&m), "open": false })).await;
    // 크기는 너무 작거나 크지 않게 맞춘다.
    assert_match(&closed, json!({ "color": "pink", "open": false, "x": 10, "y": 20, "w": 160, "h": 4000 }));
    assert_eq!(sticky_ids(&core.ok("sticky.list", json!({ "open": true })).await), Vec::<i64>::new());
    assert_eq!(sticky_ids(&core.ok("sticky.list", json!({})).await), vec![id(&m)]);

    let reopened = core.ok("sticky.open", json!({ "memoId": id(&m) })).await;
    assert_match(&reopened, json!({ "color": "pink", "open": true, "x": 10 }));
    assert_eq!(core.err("sticky.open", json!({ "memoId": 999 })).await.code, ErrorCode::NotFound);
    assert_eq!(core.err("sticky.update", json!({ "memoId": 999, "open": false })).await.code, ErrorCode::NotFound);
}

/// 스티커 메모만 모아 보고 찾을 수 있고, 떼면 보통 메모로 돌아간다
#[tokio::test]
async fn filters_and_remove() {
    let core = make_default_core();
    let plain = core.ok("memo.create", json!({ "body": "장보기 목록 보통" })).await;
    let sticky = core.ok("sticky.create", json!({ "body": "장보기 목록 스티커" })).await;
    let list = core.ok("memo.list", json!({ "sticky": true })).await;
    assert_eq!(list["total"], 1);
    assert_eq!(ids(&list["items"]), vec![id(&sticky)]);
    assert_eq!(ids(&core.ok("search", json!({ "query": "장보기", "sticky": true })).await), vec![id(&sticky)]);
    assert_eq!(core.ok("search", json!({ "query": "장보기" })).await.as_array().unwrap().len(), 2);

    core.ok("sticky.remove", json!({ "memoId": id(&sticky) })).await;
    assert_eq!(core.ok("memo.list", json!({ "sticky": true })).await["total"], 0);
    assert_eq!(core.ok("memo.get", json!({ "id": id(&sticky) })).await["memo"]["sticky"], Value::Null);
    assert_eq!(core.ok("memo.list", json!({})).await["total"], 2);
    let _ = plain;
}

/// 지운 메모의 스티커는 목록에서 빠지고, 되돌리면 다시 뜨며, 다음 실행 때 함께 정리된다
#[tokio::test]
async fn delete_restore_and_purge() {
    let dir = temp_dir();
    let data_dir = dir.path().to_path_buf();
    let first = make_core(Opts { data_dir: Some(data_dir.clone()), ..Default::default() });
    let a = first.ok("sticky.create", json!({ "body": "남길 스티커", "color": "blue" })).await;
    let b = first.ok("sticky.create", json!({ "body": "지울 스티커" })).await;
    first.ok("memo.delete", json!({ "id": id(&b) })).await;
    assert_eq!(sticky_ids(&first.ok("sticky.list", json!({ "open": true })).await), vec![id(&a)]);
    first.ok("memo.restore", json!({ "id": id(&b) })).await;
    assert_eq!(sticky_ids(&first.ok("sticky.list", json!({ "open": true })).await), vec![id(&a), id(&b)]);
    first.ok("memo.delete", json!({ "id": id(&b) })).await;
    first.close().await;
    drop(first);

    let second = make_core(Opts { data_dir: Some(data_dir), ..Default::default() });
    let list = second.ok("sticky.list", json!({})).await;
    assert_eq!(sticky_ids(&list), vec![id(&a)]);
    assert_eq!(list[0]["color"], "blue");
}
