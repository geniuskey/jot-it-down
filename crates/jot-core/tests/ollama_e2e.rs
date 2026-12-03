//! tests/core/ollama.e2e.test.ts — 실제 Ollama 인수 시나리오.
//!
//! 실제 Ollama 로 돌린다: OLLAMA_E2E=1 cargo test -p jot-core --test ollama_e2e -- --nocapture
//! OLLAMA_URL, OLLAMA_CHAT, OLLAMA_EMBED 로 대상과 모델을 바꿀 수 있다. OLLAMA_E2E 가 없으면 아무것도 하지 않는다.

mod common;

use common::*;
use jot_core::ai::worker::StepResult;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

fn enabled() -> bool {
    std::env::var("OLLAMA_E2E").as_deref() == Ok("1")
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

/// [${chatModel}] 빈자리 메모를 관련 항목으로 찾고, 다른 주제는 잇지 않는다
#[tokio::test]
async fn real_ollama_links_seat_memos_and_not_other_topics() {
    if !enabled() {
        eprintln!("OLLAMA_E2E=1 이 아니어서 건너뜀");
        return;
    }
    let base_url = env_or("OLLAMA_URL", "http://localhost:11434");
    let chat_model = env_or("OLLAMA_CHAT", "qwen3.5:4b-mlx");
    let embed_model = env_or("OLLAMA_EMBED", "qwen3-embedding:4b-q8_0");
    println!("[{chat_model}] 빈자리 메모를 관련 항목으로 찾고, 다른 주제는 잇지 않는다");

    let core = make_core(Opts { log: Some(Arc::new(|m: &str| println!("{m}"))), ..Default::default() });
    let test = core.test_ollama(&base_url).await;
    assert!(test.ok, "{:?}", test.error);
    println!(
        "models: {}",
        test.models
            .iter()
            .map(|m| format!("{}{}", m.name, if m.embedding { " (embedding)" } else { "" }))
            .collect::<Vec<_>>()
            .join(", ")
    );

    core.ok(
        "settings.update",
        json!({ "ai": { "enabled": true, "baseUrl": base_url, "chatModel": chat_model, "embedModel": embed_model } }),
    )
    .await;
    // Map 처럼 넣은 순서를 지킨다.
    let mut topic_of: Vec<(i64, &str)> = Vec::new();
    macro_rules! add {
        ($topic:expr, $body:expr) => {{
            let m = core.ok("memo.create", json!({ "body": $body })).await;
            topic_of.push((id(&m), $topic));
            m
        }};
    }
    let old = add!("seat", "빈자리부터 이동 시작");
    add!("dental", "토요일 오전 치과 예약, 보험증 챙기기");
    add!("report", "분기 보고서 3장 그래프 색상 통일");
    add!("thermal", "반도체열화상카메라 견적 다시 받기");
    drain(&core).await;
    add!("dental", "치과 스케일링 다음달로 미루기");
    add!("report", "보고서 차트 팔레트 정리");
    add!("thermal", "열화상 카메라로 웨이퍼 온도 분포 측정");
    drain(&core).await;
    let fresh = add!("seat", "좌석 맞교환에 임시 빈자리를 사용");
    let t0 = Instant::now();
    drain(&core).await;
    println!("새 메모 분석 시간: {}ms", t0.elapsed().as_millis());

    let d = core.ok("memo.get", json!({ "id": id(&fresh) })).await;
    assert!(!d.is_null());
    assert_eq!(d["memo"]["body"], "좌석 맞교환에 임시 빈자리를 사용");
    assert!(d["memo"]["title"].as_str().is_some_and(|t| !t.is_empty()), "{}", d["memo"]["title"]);
    assert!(ids(&d["related"]).contains(&id(&old)), "{}", d["related"]);
    let old_link = d["related"].as_array().unwrap().iter().find(|r| r["id"] == id(&old)).unwrap();
    assert!(js_len(old_link["reason"].as_str().unwrap()) > 1, "{old_link}");

    let topic = |id: i64| topic_of.iter().find(|(i, _)| *i == id).map(|(_, t)| *t);
    let mut cross: Vec<String> = Vec::new();
    let mut same_topic_links = 0;
    for (memo_id, t) in &topic_of {
        let md = core.ok("memo.get", json!({ "id": memo_id })).await;
        assert!(!md.is_null());
        let tags: Vec<String> =
            md["memo"]["tags"].as_array().unwrap().iter().map(|t| format!("#{}", t["name"].as_str().unwrap())).collect();
        println!("#{memo_id} [{t}] {} {}", md["memo"]["title"].as_str().unwrap_or("null"), tags.join(" "));
        for r in md["related"].as_array().unwrap() {
            let rid = r["id"].as_i64().unwrap();
            let reason = r["reason"].as_str().unwrap();
            let same = topic(rid) == Some(*t);
            println!("    {} → #{rid}: {reason}", if same { "✓" } else { "✗" });
            if same {
                same_topic_links += 1;
            } else {
                cross.push(format!("{memo_id}→{rid} {reason}"));
            }
        }
    }
    println!("같은 주제 연결 {}/4 쌍, 다른 주제 연결 {}", same_topic_links as f64 / 2.0, cross.len() as f64 / 2.0);
    assert_eq!(cross, Vec::<String>::new());

    // 끊긴 주소로 바꿔도 쓰기·검색은 되고, 되돌린 뒤 다시 시도하면 중복 없이 처리된다.
    core.ok("settings.update", json!({ "ai": { "baseUrl": "http://127.0.0.1:9" } })).await;
    let during = core.ok("memo.create", json!({ "body": "다음 주 화요일 팀 점심 장소 정하기" })).await;
    assert_eq!(core.worker.run_once().await, StepResult::Offline);
    assert_eq!(ids(&core.ok("search", json!({ "query": "점심 장" })).await), vec![id(&during)]);
    core.ok("settings.update", json!({ "ai": { "baseUrl": base_url } })).await;
    core.ok("ai.retry", json!({})).await;
    drain(&core).await;
    assert_eq!(core.ok("ai.status", json!({})).await["failed"], 0);
    assert_eq!(core.ok("memo.list", json!({})).await["total"], 9);
    assert_eq!(core.ok("memo.get", json!({ "id": id(&during) })).await["memo"]["body"], "다음 주 화요일 팀 점심 장소 정하기");
    let tag_names: Vec<String> = core
        .ok("tag.list", json!({}))
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(tag_names.iter().collect::<HashSet<_>>().len(), tag_names.len(), "{tag_names:?}");
    println!("tags: {}", tag_names.join(", "));
}
