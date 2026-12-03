use super::candidates::{cosine_all, lexical_scores, normalize_vec, passes_gate, RetrievalSignal, LEX_MIN};
use super::ollama::{OllamaClient, OllamaError, OllamaErrorKind};
use super::prompt::{analysis_schema, build_messages, parse_analysis, Candidate};
use crate::errors::Result;
use crate::store::{AnalysisResult, Applied, Job};
use crate::text::{tag_norm, truncate_cp};
use crate::types::{AiConnState, AiSettings, AiStatus, CoreEvent};
use crate::Shared;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    Disabled,
    Idle,
    Processed,
    Stale,
    Offline,
}

const MAX_ATTEMPTS: i64 = 3;
const OFFLINE_BACKOFF: [i64; 5] = [15_000, 30_000, 60_000, 120_000, 300_000];
const IDLE_WAIT: i64 = 60_000;

#[derive(Default)]
struct State {
    current: Option<i64>,
    offline: bool,
    offline_streak: usize,
    next_retry_at: Option<i64>,
    last_error: Option<String>,
    last_error_at: Option<i64>,
}

enum Failure {
    /// 분석하는 사이 메모가 바뀌었거나 지워짐.
    Superseded,
    Stopped,
    Ollama(OllamaError),
    Other(String),
}

impl From<OllamaError> for Failure {
    fn from(e: OllamaError) -> Self {
        Failure::Ollama(e)
    }
}

impl From<crate::errors::RpcError> for Failure {
    fn from(e: crate::errors::RpcError) -> Self {
        Failure::Other(e.message)
    }
}

/// 저장된 메모를 백그라운드에서 하나씩 분석한다. 입력·검색은 이 작업을 기다리지 않는다.
/// - 연결이 끊기면 작업을 대기열에 남겨 두고 점점 길게 쉬었다가 다시 시도한다.
/// - 분석하는 사이 메모가 편집·삭제되면 결과를 버린다(Store::apply_analysis).
pub struct AiWorker {
    shared: Arc<Shared>,
    state: Mutex<State>,
    wake: Notify,
    cancel: CancellationToken,
    stopped: AtomicBool,
    running: watch::Sender<bool>,
}

impl AiWorker {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        AiWorker {
            shared,
            state: Mutex::new(State::default()),
            wake: Notify::new(),
            cancel: CancellationToken::new(),
            stopped: AtomicBool::new(false),
            running: watch::Sender::new(false),
        }
    }

    fn now(&self) -> i64 {
        (self.shared.now)()
    }

    fn log(&self, msg: &str) {
        (self.shared.log)(msg);
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 작업 루프. tokio 런타임에서 spawn 한다.
    pub async fn run(self: Arc<Self>) {
        if self.running.send_replace(true) {
            return; // 이미 돌고 있다.
        }
        while !self.stopped.load(Ordering::SeqCst) {
            let result = self.run_once().await;
            if self.stopped.load(Ordering::SeqCst) {
                break;
            }
            if matches!(result, StepResult::Processed | StepResult::Stale) {
                continue;
            }
            let now = self.now();
            let delay = match result {
                StepResult::Offline => self.st().next_retry_at.map(|t| (t - now).max(0)).unwrap_or(OFFLINE_BACKOFF[0]),
                StepResult::Idle => match self.shared.with_store(|s| s.next_due_at()).ok().flatten() {
                    Some(due) => IDLE_WAIT.min((due - now).max(250)),
                    None => IDLE_WAIT,
                },
                _ => IDLE_WAIT,
            };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(delay as u64)) => {}
                _ = self.wake.notified() => {}
                _ = self.cancel.cancelled() => {}
            }
        }
        self.running.send_replace(false);
    }

    /// 루프를 멈추고 끝날 때까지 기다린다(진행 중인 요청은 끊는다).
    pub async fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.cancel.cancel();
        let mut rx = self.running.subscribe();
        let _ = rx.wait_for(|running| !*running).await;
    }

    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// 설정이 바뀌면 연결 상태를 새로 판단한다.
    pub fn settings_changed(&self) {
        {
            let mut st = self.st();
            st.offline = false;
            st.offline_streak = 0;
            st.next_retry_at = None;
            st.last_error = None;
            st.last_error_at = None;
        }
        self.emit_status();
        self.wake();
    }

    /// 다시 시도: 실패한 작업을 대기열로 돌리고 기다리던 작업도 바로 시작한다.
    pub fn retry(&self, memo_id: Option<i64>) -> Result<AiStatus> {
        self.shared.with_store(|s| {
            s.retry_failed(memo_id)?;
            s.expedite()
        })?;
        {
            let mut st = self.st();
            st.offline_streak = 0;
            st.next_retry_at = None;
        }
        self.emit_status();
        self.wake();
        self.status()
    }

    pub fn reanalyze_all(&self) -> Result<AiStatus> {
        self.shared.with_store(|s| s.reanalyze_all())?;
        self.shared.emit(CoreEvent::MemosChanged { ids: None });
        self.emit_status();
        self.wake();
        self.status()
    }

    pub fn status(&self) -> Result<AiStatus> {
        let ai = self.shared.settings().ai;
        let counts = self.shared.with_store(|s| s.job_counts())?;
        let st = self.st();
        let state = if !ai.enabled {
            AiConnState::Off
        } else if ai.chat_model.is_empty() {
            AiConnState::NeedsSetup
        } else if st.offline {
            AiConnState::Offline
        } else if st.current.is_some() {
            AiConnState::Working
        } else {
            AiConnState::Idle
        };
        Ok(AiStatus {
            enabled: ai.enabled,
            state,
            pending: counts.pending + counts.running,
            failed: counts.failed,
            running: st.current,
            last_error: st.last_error.clone(),
            last_error_at: st.last_error_at,
            next_retry_at: if st.offline { st.next_retry_at } else { None },
        })
    }

    pub(crate) fn emit_status(&self) {
        match self.status() {
            Ok(status) => self.shared.emit(CoreEvent::AiStatus { status }),
            Err(e) => self.log(&format!("AI 상태를 읽지 못함: {e}")),
        }
    }

    /// 작업 하나를 처리한다(테스트에서 직접 부른다).
    pub async fn run_once(&self) -> StepResult {
        let ai = self.shared.settings().ai;
        if !ai.enabled || ai.chat_model.is_empty() {
            return StepResult::Disabled;
        }
        let now = self.now();
        let job = match self.shared.with_store(|s| s.next_job(now)) {
            Ok(Some(job)) => job,
            Ok(None) => return StepResult::Idle,
            Err(e) => {
                self.log(&format!("AI 작업을 읽지 못함: {e}"));
                return StepResult::Idle;
            }
        };
        if !self.shared.with_store(|s| s.mark_running(&job)).unwrap_or(false) {
            return StepResult::Stale;
        }

        self.st().current = Some(job.memo_id);
        self.emit_status();
        let outcome = tokio::select! {
            r = self.analyze(&job, &ai) => r,
            _ = self.cancel.cancelled() => Err(Failure::Stopped),
        };
        let result = self.finish(&job, outcome);
        self.st().current = None;
        if !self.stopped.load(Ordering::SeqCst) {
            self.emit_status();
        }
        result
    }

    fn finish(&self, job: &Job, outcome: std::result::Result<AnalysisResult, Failure>) -> StepResult {
        let stopped = self.stopped.load(Ordering::SeqCst);
        let error = match outcome {
            Ok(result) => match self.shared.with_store(|s| s.apply_analysis(job, &result)) {
                Ok(applied) => {
                    self.mark_online();
                    if applied == Applied::Applied {
                        self.shared.emit(CoreEvent::MemoAiUpdated { id: job.memo_id });
                        self.shared.emit(CoreEvent::MemosChanged { ids: Some(vec![job.memo_id]) });
                        return StepResult::Processed;
                    }
                    return StepResult::Stale;
                }
                Err(e) => Failure::Other(e.message),
            },
            Err(e) => e,
        };
        if matches!(error, Failure::Superseded | Failure::Stopped) || stopped {
            if !stopped {
                let _ = self.shared.with_store(|s| s.requeue(job, 0));
            }
            return StepResult::Stale;
        }
        let (message, connection) = match &error {
            Failure::Ollama(e) => (e.message.clone(), e.kind == OllamaErrorKind::Connection),
            Failure::Other(m) => (m.clone(), false),
            Failure::Superseded | Failure::Stopped => unreachable!(),
        };
        let now = self.now();
        {
            let mut st = self.st();
            st.last_error = Some(message.clone());
            st.last_error_at = Some(now);
        }
        if connection {
            // 연결 문제는 메모 탓이 아니다: 시도 횟수를 올리지 않고 기다린다.
            let wait = {
                let mut st = self.st();
                st.offline = true;
                let wait = OFFLINE_BACKOFF[st.offline_streak.min(OFFLINE_BACKOFF.len() - 1)];
                st.offline_streak += 1;
                st.next_retry_at = Some(now + wait);
                wait
            };
            let _ = self.shared.with_store(|s| s.requeue(job, 0));
            self.log(&format!("AI 연결 실패, {}초 뒤 다시 시도: {message}", wait / 1000));
            return StepResult::Offline;
        }
        let last = job.attempts + 1 >= MAX_ATTEMPTS;
        let _ = self.shared.with_store(|s| s.fail_job(job, &message, last, now + 20_000 * (job.attempts + 1)));
        self.log(&format!("AI 처리 실패(메모 {}, {}회): {message}", job.memo_id, job.attempts + 1));
        self.shared.emit(CoreEvent::MemosChanged { ids: Some(vec![job.memo_id]) });
        StepResult::Processed
    }

    fn mark_online(&self) {
        let mut st = self.st();
        if st.offline || st.last_error.is_some() {
            st.offline = false;
            st.last_error = None;
            st.last_error_at = None;
        }
        st.offline_streak = 0;
        st.next_retry_at = None;
    }

    async fn analyze(&self, job: &Job, ai: &AiSettings) -> std::result::Result<AnalysisResult, Failure> {
        let memo = self.shared.with_store(|s| s.memo_for_ai(job.memo_id))?;
        let Some((memo_id, body, revision)) = memo else { return Err(Failure::Superseded) };
        if revision != job.revision {
            return Err(Failure::Superseded);
        }
        let client = OllamaClient::new(&ai.base_url, self.shared.http.clone());

        let mut vec: Option<Vec<f32>> = None;
        if !ai.embed_model.is_empty() {
            match client.embed(&ai.embed_model, &[truncate_cp(&body, 6000, "")]).await {
                Ok(mut e) => vec = e.pop().map(|v| normalize_vec(&v)),
                Err(e) if e.kind == OllamaErrorKind::Connection => return Err(e.into()),
                // 임베딩이 안 되면 글자 겹침 후보만으로 계속한다.
                Err(e) => self.log(&format!("임베딩 실패, 글자 겹침으로 대신함: {e}")),
            }
        }

        let (corpus, embedded_rows) = self.shared.with_store(|s| {
            let hidden = s.hidden_partners(memo_id)?;
            let corpus: Vec<_> = s.corpus(memo_id)?.into_iter().filter(|m| !hidden.contains(&m.id)).collect();
            let rows = if vec.is_some() { s.embeddings(&ai.embed_model, memo_id)? } else { vec![] };
            Ok((corpus, rows))
        })?;
        let by_id: HashMap<i64, &crate::store::CorpusMemo> = corpus.iter().map(|m| (m.id, m)).collect();
        let mut signals: HashMap<i64, RetrievalSignal> = HashMap::new();
        let mut picks: Vec<i64> = Vec::new();
        let mut embedded_count = 0;
        if let Some(v) = &vec {
            let rows: Vec<_> = embedded_rows.into_iter().filter(|(id, _)| by_id.contains_key(id)).collect();
            let scored = cosine_all(v, &rows);
            embedded_count = scored.len();
            let n = scored.len().max(1) as f64;
            let mean = scored.iter().map(|x| x.1).sum::<f64>() / n;
            let std = (scored.iter().map(|x| (x.1 - mean).powi(2)).sum::<f64>() / n).sqrt();
            let median = scored.get(scored.len() / 2).map(|x| x.1).unwrap_or(0.0);
            for (i, (id, score)) in scored.iter().enumerate() {
                let sig = signals.entry(*id).or_default();
                sig.emb_rank = Some(i + 1);
                sig.emb_z = Some(if std > 1e-6 { (score - mean) / std } else { 0.0 });
                sig.emb_gap = Some(score - median);
            }
            for (id, score) in scored.iter().take(5) {
                if *score >= 0.2 {
                    picks.push(*id);
                }
            }
        }
        let lex = lexical_scores(&body, &corpus, LEX_MIN);
        for (id, score) in &lex {
            signals.entry(*id).or_default().lex = Some(*score);
        }
        for (id, _) in lex.iter().take(4) {
            if !picks.contains(id) {
                picks.push(*id);
            }
        }
        picks.truncate(8);
        let (cand_tags, top_tags) = self.shared.with_store(|s| Ok((s.tag_names(&picks)?, s.top_tag_names(40)?)))?;
        let candidates: Vec<Candidate> = picks
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let m = by_id[id];
                Candidate {
                    r#ref: i as i64 + 1,
                    id: m.id,
                    body: m.body.clone(),
                    created_at: m.created_at,
                    tags: cand_tags.get(id).cloned().unwrap_or_default(),
                }
            })
            .collect();

        let messages = build_messages(&body, &candidates, &top_tags);
        let raw = client.chat(&ai.chat_model, messages, analysis_schema(), json!({ "temperature": 0 })).await?;
        let parsed = parse_analysis(&raw, &candidates)?;
        let related: Vec<(i64, String)> =
            parsed.related.into_iter().filter(|(id, _)| passes_gate(signals.get(id), embedded_count)).collect();

        // 기존 태그를 다시 쓸 때는 근거가 있어야 한다: 본문에 그 말이 있거나,
        // 이어진 메모(또는 글자가 겹치는 후보)가 그 태그를 달고 있을 때만. 새 태그는 그대로 받는다.
        let support_ids: Vec<i64> =
            related.iter().map(|r| r.0).chain(lex.iter().filter(|x| x.1 >= LEX_MIN).map(|x| x.0)).collect();
        let (existing, support) = self.shared.with_store(|s| {
            let existing: HashSet<String> = s.top_tag_names(10_000)?.iter().map(|t| tag_norm(t)).collect();
            let support: HashSet<String> = s.tag_names(&support_ids)?.into_values().flatten().map(|t| tag_norm(&t)).collect();
            Ok((existing, support))
        })?;
        let body_norm = tag_norm(&body);
        let tags = parsed
            .tags
            .into_iter()
            .filter(|t| {
                let n = tag_norm(t);
                !existing.contains(&n) || body_norm.contains(&n) || support.contains(&n)
            })
            .collect();
        Ok(AnalysisResult {
            revision: job.revision,
            title: parsed.title,
            tags,
            related,
            embedding: vec.map(|v| (ai.embed_model.clone(), v)),
        })
    }
}
