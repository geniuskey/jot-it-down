import type { AiSettings, AiStatus, CoreEvent, Settings } from '../../shared/types.ts';
import type { AnalysisResult, Job, Store } from '../store.ts';
import { tagNorm, truncateCp } from '../text.ts';
import { cosineAll, lexicalScores, normalizeVec, passesGate, type RetrievalSignal } from './candidates.ts';
import { OllamaClient, OllamaError } from './ollama.ts';
import { ANALYSIS_SCHEMA, buildMessages, parseAnalysis, type Candidate } from './prompt.ts';

export interface WorkerDeps {
  store: Store;
  settings: () => Settings;
  emit: (e: CoreEvent) => void;
  fetch?: typeof fetch;
  now?: () => number;
  log?: (msg: string) => void;
}

export type StepResult = 'disabled' | 'idle' | 'processed' | 'stale' | 'offline';

const MAX_ATTEMPTS = 3;
const OFFLINE_BACKOFF = [15_000, 30_000, 60_000, 120_000, 300_000];
const IDLE_WAIT = 60_000;

class Superseded extends Error {}

/**
 * 저장된 메모를 백그라운드에서 하나씩 분석한다. 입력·검색은 이 작업을 기다리지 않는다.
 * - 연결이 끊기면 작업을 대기열에 남겨 두고 점점 길게 쉬었다가 다시 시도한다.
 * - 분석하는 사이 메모가 편집·삭제되면 결과를 버린다(Store.applyAnalysis).
 */
export class AiWorker {
  private store: Store;
  private settings: () => Settings;
  private emit: (e: CoreEvent) => void;
  private fetchImpl: typeof fetch;
  private now: () => number;
  private log: (msg: string) => void;

  private loopPromise: Promise<void> | null = null;
  private abort: AbortController | null = null;
  private stopped = false;
  private wakeResolve: (() => void) | null = null;
  private wakeRequested = false;

  private current: number | null = null;
  private offline = false;
  private offlineStreak = 0;
  private nextRetryAt: number | null = null;
  private lastError: string | null = null;
  private lastErrorAt: number | null = null;

  constructor(deps: WorkerDeps) {
    this.store = deps.store;
    this.settings = deps.settings;
    this.emit = deps.emit;
    this.fetchImpl = deps.fetch ?? globalThis.fetch;
    this.now = deps.now ?? Date.now;
    this.log = deps.log ?? (() => {});
  }

  start() {
    if (this.loopPromise) return;
    this.stopped = false;
    this.loopPromise = this.loop();
  }

  async stop() {
    this.stopped = true;
    this.abort?.abort();
    this.wake();
    await this.loopPromise;
    this.loopPromise = null;
  }

  wake() {
    this.wakeRequested = true;
    const r = this.wakeResolve;
    this.wakeResolve = null;
    r?.();
  }

  /** 설정이 바뀌면 연결 상태를 새로 판단한다. */
  settingsChanged() {
    this.offline = false;
    this.offlineStreak = 0;
    this.nextRetryAt = null;
    this.lastError = null;
    this.lastErrorAt = null;
    this.emitStatus();
    this.wake();
  }

  /** 다시 시도: 실패한 작업을 대기열로 돌리고 기다리던 작업도 바로 시작한다. */
  retry(memoId?: number): AiStatus {
    this.store.retryFailed(memoId);
    this.store.expedite();
    this.offlineStreak = 0;
    this.nextRetryAt = null;
    this.emitStatus();
    this.wake();
    return this.status();
  }

  reanalyzeAll(): AiStatus {
    this.store.reanalyzeAll();
    this.emit({ type: 'memos-changed' });
    this.emitStatus();
    this.wake();
    return this.status();
  }

  status(): AiStatus {
    const ai = this.settings().ai;
    const counts = this.store.jobCounts();
    let state: AiStatus['state'];
    if (!ai.enabled) state = 'off';
    else if (!ai.chatModel) state = 'needs-setup';
    else if (this.offline) state = 'offline';
    else if (this.current != null) state = 'working';
    else state = 'idle';
    return {
      enabled: ai.enabled,
      state,
      pending: counts.pending + counts.running,
      failed: counts.failed,
      running: this.current,
      lastError: this.lastError,
      lastErrorAt: this.lastErrorAt,
      nextRetryAt: this.offline ? this.nextRetryAt : null,
    };
  }

  private emitStatus() {
    this.emit({ type: 'ai-status', status: this.status() });
  }

  private async loop() {
    while (!this.stopped) {
      let result: StepResult;
      try {
        result = await this.runOnce();
      } catch (e) {
        this.log(`AI 작업 루프 오류: ${(e as Error)?.stack ?? e}`);
        result = 'idle';
      }
      if (this.stopped) break;
      if (result === 'processed' || result === 'stale') continue;
      let delay = IDLE_WAIT;
      if (result === 'offline') {
        delay = this.nextRetryAt != null ? Math.max(0, this.nextRetryAt - this.now()) : OFFLINE_BACKOFF[0];
      } else if (result === 'idle') {
        const due = this.store.nextDueAt();
        if (due != null) delay = Math.min(IDLE_WAIT, Math.max(250, due - this.now()));
      }
      await this.sleep(delay);
    }
  }

  private sleep(ms: number): Promise<void> {
    if (this.wakeRequested) {
      this.wakeRequested = false;
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      const timer = setTimeout(() => {
        this.wakeResolve = null;
        resolve();
      }, ms);
      this.wakeResolve = () => {
        clearTimeout(timer);
        resolve();
      };
    }).then(() => {
      this.wakeRequested = false;
    });
  }

  /** 작업 하나를 처리한다(테스트에서 직접 부른다). */
  async runOnce(): Promise<StepResult> {
    const ai = this.settings().ai;
    if (!ai.enabled || !ai.chatModel) return 'disabled';
    const job = this.store.nextJob(this.now());
    if (!job) return 'idle';
    if (!this.store.markRunning(job)) return 'stale';

    this.current = job.memoId;
    this.emitStatus();
    try {
      const result = await this.analyze(job, ai);
      const applied = this.store.applyAnalysis(job, result);
      this.markOnline();
      if (applied === 'applied') {
        this.emit({ type: 'memo-ai-updated', id: job.memoId });
        this.emit({ type: 'memos-changed', ids: [job.memoId] });
        return 'processed';
      }
      return 'stale';
    } catch (e) {
      if (e instanceof Superseded || this.stopped) {
        if (!this.stopped) this.store.requeue(job, 0);
        return 'stale';
      }
      const message = e instanceof Error ? e.message : String(e);
      this.lastError = message;
      this.lastErrorAt = this.now();
      if (e instanceof OllamaError && e.kind === 'connection') {
        // 연결 문제는 메모 탓이 아니다: 시도 횟수를 올리지 않고 기다린다.
        this.offline = true;
        const wait = OFFLINE_BACKOFF[Math.min(this.offlineStreak, OFFLINE_BACKOFF.length - 1)];
        this.offlineStreak++;
        this.nextRetryAt = this.now() + wait;
        this.store.requeue(job, 0);
        this.log(`AI 연결 실패, ${wait / 1000}초 뒤 다시 시도: ${message}`);
        return 'offline';
      }
      const final = job.attempts + 1 >= MAX_ATTEMPTS;
      this.store.failJob(job, message, final, this.now() + 20_000 * (job.attempts + 1));
      this.log(`AI 처리 실패(메모 ${job.memoId}, ${job.attempts + 1}회): ${message}`);
      this.emit({ type: 'memos-changed', ids: [job.memoId] });
      return 'processed';
    } finally {
      this.abort = null;
      this.current = null;
      if (!this.stopped) this.emitStatus();
    }
  }

  private markOnline() {
    if (this.offline || this.lastError) {
      this.offline = false;
      this.lastError = null;
      this.lastErrorAt = null;
    }
    this.offlineStreak = 0;
    this.nextRetryAt = null;
  }

  private async analyze(job: Job, ai: AiSettings): Promise<AnalysisResult> {
    const memo = this.store.memoForAi(job.memoId);
    if (!memo || memo.revision !== job.revision) throw new Superseded();
    this.abort = new AbortController();
    const client = new OllamaClient(ai.baseUrl, this.fetchImpl, this.abort.signal);

    let vec: Float32Array | null = null;
    if (ai.embedModel) {
      try {
        const [e] = await client.embed(ai.embedModel, [truncateCp(memo.body, 6000, '')]);
        vec = normalizeVec(e);
      } catch (e) {
        if (e instanceof OllamaError && e.kind === 'connection') throw e;
        // 임베딩이 안 되면 글자 겹침 후보만으로 계속한다.
        this.log(`임베딩 실패, 글자 겹침으로 대신함: ${(e as Error).message}`);
      }
    }

    const hidden = this.store.hiddenPartners(memo.id);
    const corpus = this.store.corpus(memo.id).filter((m) => !hidden.has(m.id));
    const byId = new Map(corpus.map((m) => [m.id, m]));
    const signals = new Map<number, RetrievalSignal>();
    const signal = (id: number) => {
      let sig = signals.get(id);
      if (!sig) signals.set(id, (sig = {}));
      return sig;
    };
    const picks: number[] = [];
    let embeddedCount = 0;
    if (vec) {
      const rows = this.store.embeddings(ai.embedModel, memo.id).filter((r) => byId.has(r.memoId));
      const scored = cosineAll(vec, rows);
      embeddedCount = scored.length;
      const mean = scored.reduce((s, x) => s + x.score, 0) / (scored.length || 1);
      const std = Math.sqrt(scored.reduce((s, x) => s + (x.score - mean) ** 2, 0) / (scored.length || 1));
      const median = scored.length ? scored[Math.floor(scored.length / 2)].score : 0;
      scored.forEach((x, i) => {
        const sig = signal(x.id);
        sig.embRank = i + 1;
        sig.embZ = std > 1e-6 ? (x.score - mean) / std : 0;
        sig.embGap = x.score - median;
      });
      for (const x of scored.slice(0, 5)) if (x.score >= 0.2) picks.push(x.id);
    }
    const lex = lexicalScores(memo.body, corpus);
    for (const x of lex) signal(x.id).lex = x.score;
    for (const x of lex.slice(0, 4)) if (!picks.includes(x.id)) picks.push(x.id);
    const ids = picks.slice(0, 8);
    const candTags = this.store.tagNames(ids);
    const candidates: Candidate[] = ids.map((id, i) => {
      const m = byId.get(id)!;
      return { ref: i + 1, id: m.id, title: m.title, body: m.body, createdAt: m.createdAt, tags: candTags.get(id) ?? [] };
    });

    const messages = buildMessages(memo.body, candidates, this.store.topTagNames(40));
    const raw = await client.chat(ai.chatModel, messages, ANALYSIS_SCHEMA, { temperature: 0 });
    const parsed = parseAnalysis(raw, candidates);
    const related = parsed.related.filter((r) => passesGate(signals.get(r.id), embeddedCount));

    // 기존 태그를 다시 쓸 때는 근거가 있어야 한다: 본문에 그 말이 있거나,
    // 이어진 메모(또는 글자가 겹치는 후보)가 그 태그를 달고 있을 때만. 새 태그는 그대로 받는다.
    const existing = new Set(this.store.topTagNames(10_000).map(tagNorm));
    const bodyNorm = tagNorm(memo.body);
    const supportIds = [...related.map((r) => r.id), ...lex.filter((x) => x.score >= 0.06).map((x) => x.id)];
    const support = new Set([...this.store.tagNames(supportIds).values()].flat().map(tagNorm));
    const tags = parsed.tags.filter((t) => {
      const n = tagNorm(t);
      return !existing.has(n) || bodyNorm.includes(n) || support.has(n);
    });
    return {
      revision: job.revision,
      title: parsed.title,
      tags,
      related,
      embedding: vec ? { model: ai.embedModel, vec } : null,
    };
  }
}
