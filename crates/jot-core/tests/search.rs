//! tests/core/search.test.ts — 전체 본문 부분 검색

mod common;

use common::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

fn highlighted(hit: &Value) -> Vec<String> {
    hit["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["h"] == true)
        .map(|s| s["t"].as_str().unwrap().to_string())
        .collect()
}

fn joined(hit: &Value) -> String {
    hit["segments"].as_array().unwrap().iter().map(|s| s["t"].as_str().unwrap()).collect()
}

/// 한글 단어 중간 일치를 찾고 강조한다 (반도체열화상카메라 → 화상카)
#[tokio::test]
async fn finds_and_highlights_a_match_inside_a_korean_word() {
    let core = make_default_core();
    core.ok("memo.create", json!({ "body": "오늘 본 반도체열화상카메라 견적 받기" })).await;
    core.ok("memo.create", json!({ "body": "전혀 다른 메모" })).await;
    let hits = core.ok("search", json!({ "query": "화상카" })).await;
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(highlighted(&hits[0]), vec!["화상카"]);
    assert!(joined(&hits[0]).contains("반도체열화상카메라"));
}

/// 영문 대소문자를 구분하지 않고, 원문 표기 그대로 강조한다
#[tokio::test]
async fn ignores_latin_case_and_highlights_original_spelling() {
    let core = make_default_core();
    core.ok("memo.create", json!({ "body": "FLIR Thermal Camera 렌탈" })).await;
    let hits = core.ok("search", json!({ "query": "thermal CAM" })).await;
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(highlighted(&hits[0]), vec!["Thermal", "Cam"]);
}

/// 숫자와 기호를 글자 그대로 찾는다
#[tokio::test]
async fn finds_digits_and_symbols_literally() {
    let core = make_default_core();
    let target = core.ok("memo.create", json!({ "body": "C++ 빌드 50% 완료 (v2.1) a_b \"인용\" #해시 x*y 3.14" })).await;
    core.ok("memo.create", json!({ "body": "C 빌드 500 완료 v21 ab 인용 해시 xy 314" })).await;
    for q in ["C++", "50%", "(v2.1)", "a_b", "\"인용\"", "#해시", "x*y", "3.14", "%", "_", "*"] {
        let hits = core.ok("search", json!({ "query": q })).await;
        assert_eq!(ids(&hits), vec![id(&target)], "검색어 {q}");
    }
}

/// 한두 글자 검색어도 찾는다
#[tokio::test]
async fn finds_one_and_two_character_queries() {
    let core = make_default_core();
    let m = core.ok("memo.create", json!({ "body": "반도체열화상카메라" })).await;
    assert_eq!(ids(&core.ok("search", json!({ "query": "화" })).await), vec![id(&m)]);
    assert_eq!(ids(&core.ok("search", json!({ "query": "카메" })).await), vec![id(&m)]);
    assert_eq!(core.ok("search", json!({ "query": "없" })).await, json!([]));
}

/// 여러 조각은 모두 들어 있어야 한다
#[tokio::test]
async fn requires_every_term() {
    let core = make_default_core();
    let m = core.ok("memo.create", json!({ "body": "반도체 공정용 열화상카메라" })).await;
    assert_eq!(ids(&core.ok("search", json!({ "query": "반도체 카메라" })).await), vec![id(&m)]);
    assert_eq!(core.ok("search", json!({ "query": "반도체 비행기" })).await, json!([]));
}

/// 수정하면 새 내용으로 검색되고, 삭제하면 결과에서 빠진다
#[tokio::test]
async fn follows_edits_deletes_and_restores() {
    let core = make_default_core();
    let m = core.ok("memo.create", json!({ "body": "처음 적은 문장" })).await;
    core.ok("memo.update", json!({ "id": id(&m), "body": "고쳐 쓴 열화상카메라 문장" })).await;
    assert_eq!(core.ok("search", json!({ "query": "처음 적은" })).await, json!([]));
    assert_eq!(ids(&core.ok("search", json!({ "query": "화상카" })).await), vec![id(&m)]);

    core.ok("memo.delete", json!({ "id": id(&m) })).await;
    assert_eq!(core.ok("search", json!({ "query": "화상카" })).await, json!([]));
    assert_eq!(core.ok("search", json!({ "query": "고" })).await, json!([]));

    core.ok("memo.restore", json!({ "id": id(&m) })).await;
    assert_eq!(ids(&core.ok("search", json!({ "query": "화상카" })).await), vec![id(&m)]);
}

/// 긴 본문은 일치 위치 주변 문장만 보여 준다
#[tokio::test]
async fn long_bodies_show_only_the_text_around_the_match() {
    let core = make_default_core();
    let filler = "가나다라마바사 ".repeat(40);
    core.ok("memo.create", json!({ "body": format!("{filler}\n여기서 반도체열화상카메라 이야기\n{filler}") })).await;
    let hits = core.ok("search", json!({ "query": "화상카" })).await;
    let text = joined(&hits[0]);
    assert!(text.starts_with('…'), "{text}");
    assert!(text.contains("여기서 반도체열화상카메라"), "{text}");
    assert!(js_len(&text) < 220, "길이 {}: {text}", js_len(&text));
}

/// 최근 수정한 메모가 먼저 나온다
#[tokio::test]
async fn most_recently_edited_comes_first() {
    let t = Arc::new(AtomicI64::new(1_000_000));
    let now = {
        let t = t.clone();
        Arc::new(move || t.fetch_add(1000, Ordering::SeqCst) + 1000)
    };
    let core = make_core(Opts { now: Some(now), ..Default::default() });
    let a = core.ok("memo.create", json!({ "body": "공통 단어 하나" })).await;
    let b = core.ok("memo.create", json!({ "body": "공통 단어 둘" })).await;
    assert_eq!(ids(&core.ok("search", json!({ "query": "공통" })).await), vec![id(&b), id(&a)]);
    core.ok("memo.update", json!({ "id": id(&a), "body": "공통 단어 하나 (고침)" })).await;
    assert_eq!(ids(&core.ok("search", json!({ "query": "공통" })).await), vec![id(&a), id(&b)]);
}
