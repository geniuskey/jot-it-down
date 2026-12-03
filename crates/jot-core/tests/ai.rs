//! tests/core/ai.test.ts — AI 관련 메모와 자동 정리

mod common;

use common::*;
use jot_core::ai::worker::StepResult;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

async fn setup_with(embed: bool) -> (Arc<FakeOllama>, TestCore) {
    let fake = FakeOllama::new();
    let core = make_core(Opts { http: Some(fake.http()), ..Default::default() });
    enable_ai(&core, embed).await;
    (fake, core)
}

async fn setup() -> (Arc<FakeOllama>, TestCore) {
    setup_with(true).await
}

async fn get(core: &TestCore, id: i64) -> Value {
    let d = core.ok("memo.get", json!({ "id": id })).await;
    assert!(!d.is_null(), "메모 {id} 가 없음");
    d
}

fn tag_pairs(memo: &Value) -> Vec<(String, String)> {
    memo["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["name"].as_str().unwrap().to_string(), t["source"].as_str().unwrap().to_string()))
        .collect()
}

fn len(v: &Value) -> usize {
    v.as_array().unwrap_or_else(|| panic!("배열이 아님: {v}")).len()
}

/// AI가 꺼져 있으면 아무 데이터도 보내지 않는다
#[tokio::test]
async fn sends_nothing_when_ai_is_off() {
    let fake = FakeOllama::new();
    let core = make_core(Opts { http: Some(fake.http()), ..Default::default() });
    core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    assert_eq!(core.worker.run_once().await, StepResult::Disabled);
    assert_eq!(fake.calls(), Vec::<String>::new());
    assert_eq!(core.ok("memo.list", json!({})).await["items"][0]["ai"], "off");
}

/// 관련 메모를 이유와 함께 추천하고, 제목·태그를 붙이되 원문은 바꾸지 않는다
#[tokio::test]
async fn recommends_related_with_reason_and_never_touches_the_body() {
    let (fake, core) = setup().await;
    let a = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    drain(&core).await;
    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    assert_eq!(get(&core, id(&b)).await["memo"]["ai"], "pending");
    drain(&core).await;

    let detail = get(&core, id(&b)).await;
    assert_eq!(detail["memo"]["body"], "좌석 맞교환에 임시 빈자리를 사용");
    assert_eq!(detail["memo"]["ai"], "done");
    assert_eq!(detail["memo"]["title"], js_slice("좌석 맞교환에 임시 빈자리를 사용", 20));
    assert_eq!(detail["memo"]["titleSource"], "ai");
    assert_eq!(tag_pairs(&detail["memo"]), vec![("좌석배치".to_string(), "ai".to_string())]);
    assert_eq!(len(&detail["related"]), 1, "{}", detail["related"]);
    assert_match(&detail["related"][0], json!({ "id": id(&a), "reason": "둘 다 빈자리를 써서 자리를 옮기는 방법" }));
    // 예전 메모에서도 새 메모로 거슬러 갈 수 있다.
    assert_eq!(ids(&get(&core, id(&a)).await["related"]), vec![id(&b)]);
    assert_eq!(get(&core, id(&a)).await["memo"]["body"], "빈자리부터 이동 시작");
    // 데이터는 설정한 Ollama 로만 갔다.
    let calls = fake.calls();
    assert!(calls.iter().all(|u| u.starts_with("http://studio.test:11434/")), "{calls:?}");
}

/// 근거가 없으면 추천 없이 둔다
#[tokio::test]
async fn leaves_no_recommendation_without_grounds() {
    let (_fake, core) = setup().await;
    core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    let m = core.ok("memo.create", json!({ "body": "반도체열화상카메라 견적" })).await;
    drain(&core).await;
    let d = get(&core, id(&m)).await;
    assert_eq!(d["related"], json!([]));
    assert_eq!(d["memo"]["ai"], "done");
}

/// 기존 태그를 다시 쓰고, 다시 시도해도 메모·태그·추천이 중복되지 않는다
#[tokio::test]
async fn reuses_existing_tags_and_retries_do_not_duplicate() {
    let (_fake, core) = setup().await;
    let a = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    core.ok("memo.addTag", json!({ "id": id(&a), "name": "좌석 배치" })).await;
    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    drain(&core).await;
    for _ in 0..3 {
        core.ok("ai.retry", json!({ "id": id(&b) })).await;
        drain(&core).await;
    }
    let tags = core.ok("tag.list", json!({})).await;
    assert_eq!(len(&tags), 1, "{tags}");
    assert_match(&tags[0], json!({ "name": "좌석 배치", "count": 2 }));
    assert_eq!(core.ok("memo.list", json!({})).await["total"], 2);
    assert_eq!(len(&get(&core, id(&b)).await["related"]), 1);
    assert_eq!(len(&get(&core, id(&b)).await["memo"]["tags"]), 1);
}

/// 편집 전 내용으로 만든 결과는 버리고, 최신 내용으로 다시 분석한다
#[tokio::test]
async fn discards_results_for_an_outdated_body_and_reanalyzes() {
    let (fake, core) = setup().await;
    let m = core.ok("memo.create", json!({ "body": "처음 내용" })).await;
    let gate = Gate::new();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    {
        let (gate, seen) = (gate.clone(), seen.clone());
        fake.set_chat_handler(chat_async(move |req| {
            let (gate, seen) = (gate.clone(), seen.clone());
            async move {
                let first = {
                    let mut s = seen.lock().unwrap();
                    s.push(req.new_memo.clone());
                    s.len() == 1
                };
                if first {
                    gate.wait().await;
                }
                json!({ "title": format!("제목:{}", req.new_memo), "tags": [], "judgments": [] })
            }
        }));
    }
    let (result, ()) = tokio::join!(core.worker.run_once(), async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        core.ok("memo.update", json!({ "id": id(&m), "body": "고친 내용" })).await;
        gate.release();
    });
    assert_eq!(result, StepResult::Stale);
    assert_eq!(get(&core, id(&m)).await["memo"]["title"], Value::Null);

    drain(&core).await;
    let d = get(&core, id(&m)).await;
    assert_eq!(*seen.lock().unwrap(), vec!["처음 내용", "고친 내용"]);
    assert_eq!(d["memo"]["title"], "제목:고친 내용");
    assert_eq!(d["memo"]["body"], "고친 내용");
}

/// 분석 중에 삭제한 메모는 다시 나타나지 않는다
#[tokio::test]
async fn memo_deleted_during_analysis_stays_deleted() {
    let (fake, core) = setup().await;
    let a = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    drain(&core).await;
    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    let gate = Gate::new();
    let base = fake.chat_handler();
    {
        let (gate, base) = (gate.clone(), base.clone());
        fake.set_chat_handler(chat_async(move |req| {
            let (gate, base) = (gate.clone(), base.clone());
            async move {
                gate.wait().await;
                base(req).await
            }
        }));
    }
    let (result, ()) = tokio::join!(core.worker.run_once(), async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        core.ok("memo.delete", json!({ "id": id(&b) })).await;
        gate.release();
    });
    assert_eq!(result, StepResult::Stale);
    assert_eq!(core.ok("memo.get", json!({ "id": id(&b) })).await, Value::Null);
    assert_eq!(get(&core, id(&a)).await["related"], json!([]));
    assert_eq!(ids(&core.ok("memo.list", json!({})).await["items"]), vec![id(&a)]);
    assert_eq!(core.ok("search", json!({ "query": "맞교환" })).await, json!([]));

    // 관련 메모로 걸린 쪽을 지워도 추천에서 빠진다.
    fake.set_chat_handler(base);
    core.ok("memo.restore", json!({ "id": id(&b) })).await;
    drain(&core).await;
    assert_eq!(ids(&get(&core, id(&b)).await["related"]), vec![id(&a)]);
    core.ok("memo.delete", json!({ "id": id(&a) })).await;
    assert_eq!(get(&core, id(&b)).await["related"], json!([]));
    assert_eq!(get(&core, id(&b)).await["memo"]["relatedCount"], 0);
}

/// 사용자가 고친 제목, 뗀 태그, 숨긴 추천은 다시 분석해도 되살아나지 않는다
#[tokio::test]
async fn user_edits_survive_reanalysis() {
    let (_fake, core) = setup().await;
    let a = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    drain(&core).await;
    let d = get(&core, id(&b)).await;
    assert_eq!(ids(&d["related"]), vec![id(&a)]);

    core.ok("memo.setTitle", json!({ "id": id(&b), "title": "내가 붙인 제목" })).await;
    core.ok("memo.removeTag", json!({ "id": id(&b), "tagId": d["memo"]["tags"][0]["id"] })).await;
    core.ok("memo.addTag", json!({ "id": id(&b), "name": "내 태그" })).await;
    core.ok("memo.hideRelated", json!({ "id": id(&b), "relatedId": id(&a) })).await;

    core.ok("ai.reanalyzeAll", json!({})).await;
    drain(&core).await;
    let d = get(&core, id(&b)).await;
    assert_eq!(d["memo"]["title"], "내가 붙인 제목");
    assert_eq!(tag_pairs(&d["memo"]), vec![("내 태그".to_string(), "user".to_string())]);
    assert_eq!(d["related"], json!([]));
    assert_eq!(get(&core, id(&a)).await["related"], json!([]));

    // 비운 제목도 그대로 비어 있다.
    core.ok("memo.setTitle", json!({ "id": id(&b), "title": null })).await;
    core.ok("ai.retry", json!({ "id": id(&b) })).await;
    drain(&core).await;
    assert_eq!(get(&core, id(&b)).await["memo"]["title"], Value::Null);
}

/// Ollama가 꺼져 있어도 쓰기·편집·검색이 되고, 복구 뒤 다시 시도하면 중복 없이 처리된다
#[tokio::test]
async fn works_offline_and_recovers_without_duplicates() {
    let (fake, core) = setup().await;
    fake.set_offline(true);
    let a = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    assert_eq!(core.worker.run_once().await, StepResult::Offline);
    let st = core.ok("ai.status", json!({})).await;
    assert_eq!(st["state"], "offline");
    assert_eq!(st["pending"], 1);
    assert_eq!(st["failed"], 0);
    let last_error = st["lastError"].as_str().unwrap_or_else(|| panic!("lastError 가 없음: {st}"));
    assert!(last_error.contains("연결할 수 없습니다"), "{last_error}");
    assert!(!st["nextRetryAt"].is_null(), "{st}");

    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    core.ok("memo.update", json!({ "id": id(&a), "body": "빈자리부터 이동 시작 (확인)" })).await;
    assert_eq!(ids(&core.ok("search", json!({ "query": "맞교환" })).await), vec![id(&b)]);
    assert_eq!(core.worker.run_once().await, StepResult::Offline);

    fake.set_offline(false);
    core.ok("ai.retry", json!({})).await;
    drain(&core).await;
    let st = core.ok("ai.status", json!({})).await;
    assert_match(&st, json!({ "state": "idle", "pending": 0, "failed": 0, "lastError": null }));
    let d = get(&core, id(&b)).await;
    assert_eq!(d["memo"]["body"], "좌석 맞교환에 임시 빈자리를 사용");
    assert_eq!(ids(&d["related"]), vec![id(&a)]);
    assert_eq!(core.ok("memo.list", json!({})).await["total"], 2);
    assert_eq!(len(&core.ok("tag.list", json!({})).await), 1);
}

/// 모델 응답이 계속 잘못되면 실패로 표시하고, 다시 시도할 수 있다
#[tokio::test]
async fn marks_failed_after_repeated_bad_answers_and_can_retry() {
    let clock = TestClock::at(1_000_000);
    let fake = FakeOllama::new();
    let core = make_core(Opts { http: Some(fake.http()), now: Some(clock.now()), ..Default::default() });
    enable_ai(&core, true).await;
    fake.on_chat(|_| json!("이건 JSON 이 아님"));
    let m = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    for _ in 0..3 {
        assert_eq!(core.worker.run_once().await, StepResult::Processed);
        clock.tick(120_000);
    }
    assert_eq!(core.worker.run_once().await, StepResult::Idle);
    let d = get(&core, id(&m)).await;
    assert_eq!(d["memo"]["ai"], "failed");
    let ai_error = d["aiError"].as_str().unwrap_or_else(|| panic!("aiError 가 없음: {d}"));
    assert!(ai_error.contains("JSON"), "{ai_error}");
    assert_eq!(core.ok("ai.status", json!({})).await["failed"], 1);

    fake.on_chat(|_| json!({ "title": "좌석 이동 순서", "tags": ["좌석배치"], "judgments": [] }));
    core.ok("ai.retry", json!({})).await;
    drain(&core).await;
    let d = get(&core, id(&m)).await;
    assert_match(&d["memo"], json!({ "ai": "done", "title": "좌석 이동 순서" }));
    assert_eq!(d["aiError"], Value::Null);
}

/// 임베딩이 실패해도 글자 겹침 후보로 추천한다
#[tokio::test]
async fn falls_back_to_lexical_candidates_when_embedding_fails() {
    let (fake, core) = setup().await;
    fake.set_embed_fails(true);
    let a = core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    drain(&core).await;
    assert_eq!(ids(&get(&core, id(&b)).await["related"]), vec![id(&a)]);
}

/// 모델이 후보에 없는 번호를 대면 무시한다
#[tokio::test]
async fn ignores_refs_that_are_not_candidates() {
    let (fake, core) = setup().await;
    core.ok("memo.create", json!({ "body": "빈자리부터 이동 시작" })).await;
    let b = core.ok("memo.create", json!({ "body": "좌석 맞교환에 임시 빈자리를 사용" })).await;
    fake.on_chat(|_| {
        json!({
            "title": "t",
            "tags": [],
            "judgments": [
                { "ref": 99, "shared": "없는 후보", "verdict": "관련" },
                { "ref": 1, "shared": "", "verdict": "관련" },
                { "ref": 1, "shared": "빈자리", "verdict": "무관" },
            ],
        })
    });
    drain(&core).await;
    assert_eq!(get(&core, id(&b)).await["related"], json!([]));
}
