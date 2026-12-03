import type {
  Draft,
  Memo,
  MemoAiState,
  MemoDetail,
  MemoSummary,
  RelatedMemo,
  SearchHit,
  Settings,
  SettingsPatch,
  TagInfo,
  TagRef,
  TagSource,
  TitleSource,
} from '../shared/types.ts';
import { Db, type SqlParam } from './db.ts';
import { RpcError } from './errors.ts';
import { applyPatch, mergeSettings } from './settings.ts';
import {
  buildSnippet,
  cleanTagName,
  containsAll,
  cpLength,
  findRanges,
  firstLine,
  fold,
  isBlank,
  normalizeBody,
  oneLine,
  preview,
  splitTerms,
  tagNorm,
} from './text.ts';

export interface Job {
  memoId: number;
  revision: number;
  attempts: number;
}

export interface AnalysisResult {
  revision: number;
  title: string | null;
  tags: string[];
  related: { id: number; reason: string }[];
  embedding: { model: string; vec: Float32Array } | null;
}

export interface CorpusMemo {
  id: number;
  body: string;
  title: string | null;
  createdAt: number;
}

interface MemoRow {
  id: number;
  body: string;
  title: string | null;
  title_source: TitleSource;
  revision: number;
  created_at: number;
  updated_at: number;
  deleted_at: number | null;
  job_status: string | null;
  related_count: number;
}

const MEMO_SELECT = `
  SELECT m.id, m.body, m.title, m.title_source, m.revision, m.created_at, m.updated_at, m.deleted_at,
         j.status AS job_status,
         (SELECT count(*) FROM memo_links l JOIN memos o ON o.id = l.b WHERE l.a = m.id AND o.deleted_at IS NULL)
       + (SELECT count(*) FROM memo_links l JOIN memos o ON o.id = l.a WHERE l.b = m.id AND o.deleted_at IS NULL)
           AS related_count
    FROM memos m LEFT JOIN ai_jobs j ON j.memo_id = m.id`;

const DRAFT_ID = /^[A-Za-z0-9_-]{1,64}$/;

export interface StoreOptions {
  now?: () => number;
  aiEnabled?: () => boolean;
  /** 편집 뒤 AI가 다시 분석하기까지 기다리는 시간(연속 입력 중 재분석 방지). */
  editSettleMs?: number;
}

export class Store {
  readonly db: Db;
  private now: () => number;
  private aiEnabled: () => boolean;
  private editSettleMs: number;

  constructor(db: Db, opts: StoreOptions = {}) {
    this.db = db;
    this.now = opts.now ?? Date.now;
    this.aiEnabled = opts.aiEnabled ?? (() => false);
    this.editSettleMs = opts.editSettleMs ?? 8_000;
  }

  // ───────────────────────── 메모 ─────────────────────────

  createMemo(rawBody: string, draftId?: string | null): Memo {
    const body = normalizeBody(String(rawBody ?? ''));
    if (isBlank(body)) throw new RpcError('EMPTY', '빈 메모는 저장하지 않습니다.');
    const now = this.now();
    const id = this.db.tx(() => {
      const { lastId } = this.db.run('INSERT INTO memos (body, created_at, updated_at) VALUES (?, ?, ?)', body, now, now);
      this.enqueue(lastId, 1, now);
      if (draftId) this.db.run('DELETE FROM drafts WHERE id = ?', String(draftId));
      return lastId;
    });
    return this.getMemo(id)!;
  }

  updateMemo(id: number, rawBody: string): Memo {
    const body = normalizeBody(String(rawBody ?? ''));
    if (isBlank(body)) {
      throw new RpcError('EMPTY', '본문이 비면 저장하지 않습니다. 메모를 지우려면 삭제를 쓰세요.');
    }
    const now = this.now();
    this.db.tx(() => {
      const row = this.db.get<{ revision: number; body: string; deleted_at: number | null }>(
        'SELECT revision, body, deleted_at FROM memos WHERE id = ?',
        id,
      );
      if (!row || row.deleted_at != null) throw new RpcError('NOT_FOUND', '메모를 찾을 수 없습니다.');
      if (row.body === body) return;
      const revision = row.revision + 1;
      this.db.run('UPDATE memos SET body = ?, revision = ?, updated_at = ? WHERE id = ?', body, revision, now, id);
      this.enqueue(id, revision, now + this.editSettleMs);
    });
    return this.getMemo(id)!;
  }

  /** 지운 메모는 목록·검색·추천에서 바로 빠지고, 다음 실행 때 완전히 삭제된다. */
  deleteMemo(id: number): void {
    const r = this.db.run('UPDATE memos SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL', this.now(), id);
    if (!r.changes && !this.db.get('SELECT 1 FROM memos WHERE id = ?', id)) {
      throw new RpcError('NOT_FOUND', '메모를 찾을 수 없습니다.');
    }
  }

  restoreMemo(id: number): void {
    const r = this.db.run('UPDATE memos SET deleted_at = NULL WHERE id = ?', id);
    if (!r.changes) throw new RpcError('NOT_FOUND', '되돌릴 메모가 없습니다. 이미 완전히 삭제되었습니다.');
  }

  purgeDeleted(): number {
    return this.db.tx(() => {
      const r = this.db.run('DELETE FROM memos WHERE deleted_at IS NOT NULL');
      this.dropOrphanTags();
      return r.changes;
    });
  }

  getMemo(id: number): Memo | null {
    const row = this.db.get<MemoRow>(`${MEMO_SELECT} WHERE m.id = ? AND m.deleted_at IS NULL`, id);
    if (!row) return null;
    const tags = this.tagsFor([row.id]).get(row.id) ?? [];
    return { ...this.summary(row, tags), body: row.body, revision: row.revision };
  }

  getDetail(id: number): MemoDetail | null {
    const memo = this.getMemo(id);
    if (!memo) return null;
    const rows = this.db.all<{ id: number; title: string | null; body: string; created_at: number; reason: string }>(
      `SELECT o.id, o.title, o.body, o.created_at, l.reason
         FROM memo_links l
         JOIN memos o ON o.id = (CASE WHEN l.a = ? THEN l.b ELSE l.a END)
        WHERE (l.a = ? OR l.b = ?) AND o.deleted_at IS NULL
        ORDER BY l.created_at DESC
        LIMIT 12`,
      id,
      id,
      id,
    );
    const related: RelatedMemo[] = rows.map((r) => ({
      id: r.id,
      title: r.title,
      preview: preview(r.body, 120),
      reason: r.reason,
      createdAt: r.created_at,
    }));
    const job = this.db.get<{ status: string; last_error: string | null }>(
      'SELECT status, last_error FROM ai_jobs WHERE memo_id = ?',
      id,
    );
    return { memo, related, aiError: job?.status === 'failed' ? job.last_error : null };
  }

  listMemos(opts: { tagId?: number | null; limit?: number; offset?: number } = {}): { items: MemoSummary[]; total: number } {
    const tagId = opts.tagId ?? null;
    const limit = clampInt(opts.limit, 1, 500, 200);
    const offset = clampInt(opts.offset, 0, 1e9, 0);
    const where = `WHERE m.deleted_at IS NULL
      AND (?1 IS NULL OR EXISTS (SELECT 1 FROM memo_tags mt WHERE mt.memo_id = m.id AND mt.tag_id = ?1))`;
    const rows = this.db.all<MemoRow>(
      `${MEMO_SELECT} ${where} ORDER BY m.updated_at DESC, m.id DESC LIMIT ?2 OFFSET ?3`,
      tagId,
      limit,
      offset,
    );
    const total = Number(this.db.get<{ n: number }>(`SELECT count(*) AS n FROM memos m ${where}`, tagId)!.n);
    const tags = this.tagsFor(rows.map((r) => r.id));
    return { items: rows.map((r) => this.summary(r, tags.get(r.id) ?? [])), total };
  }

  memoCount(): number {
    return Number(this.db.get<{ n: number }>('SELECT count(*) AS n FROM memos WHERE deleted_at IS NULL')!.n);
  }

  /** 사용자가 정한 제목은 AI가 다시 덮어쓰지 않는다. 비우면 '제목 없음'으로 고정된다. */
  setTitle(id: number, rawTitle: string | null): Memo {
    const title = rawTitle == null ? null : oneLine(String(rawTitle), 80) || null;
    const r = this.db.run(
      "UPDATE memos SET title = ?, title_source = 'user' WHERE id = ? AND deleted_at IS NULL",
      title,
      id,
    );
    if (!r.changes) throw new RpcError('NOT_FOUND', '메모를 찾을 수 없습니다.');
    return this.getMemo(id)!;
  }

  addTag(id: number, rawName: string): Memo {
    const name = cleanTagName(String(rawName ?? ''));
    if (!name) throw new RpcError('INVALID', '태그 이름이 비어 있습니다.');
    this.db.tx(() => {
      this.requireMemo(id);
      const tagId = this.ensureTag(name);
      this.db.run(
        `INSERT INTO memo_tags (memo_id, tag_id, source, created_at) VALUES (?, ?, 'user', ?)
         ON CONFLICT (memo_id, tag_id) DO UPDATE SET source = 'user'`,
        id,
        tagId,
        this.now(),
      );
      this.db.run('DELETE FROM tag_suppressions WHERE memo_id = ? AND norm = ?', id, tagNorm(name));
    });
    return this.getMemo(id)!;
  }

  /** 사용자가 뗀 태그는 기억해 두고 자동 처리가 다시 붙이지 않게 한다. */
  removeTag(id: number, tagId: number): Memo {
    this.db.tx(() => {
      this.requireMemo(id);
      const tag = this.db.get<{ norm: string }>('SELECT norm FROM tags WHERE id = ?', tagId);
      this.db.run('DELETE FROM memo_tags WHERE memo_id = ? AND tag_id = ?', id, tagId);
      if (tag) this.db.run('INSERT OR IGNORE INTO tag_suppressions (memo_id, norm) VALUES (?, ?)', id, tag.norm);
      this.dropOrphanTags();
    });
    return this.getMemo(id)!;
  }

  hideRelated(id: number, relatedId: number): void {
    if (id === relatedId) return;
    const [a, b] = id < relatedId ? [id, relatedId] : [relatedId, id];
    this.db.tx(() => {
      this.db.run('DELETE FROM memo_links WHERE a = ? AND b = ?', a, b);
      if (this.db.get('SELECT 1 FROM memos WHERE id = ?', a) && this.db.get('SELECT 1 FROM memos WHERE id = ?', b)) {
        this.db.run('INSERT OR IGNORE INTO hidden_links (a, b, created_at) VALUES (?, ?, ?)', a, b, this.now());
      }
    });
  }

  listTags(): TagInfo[] {
    return this.db
      .all<{ id: number; name: string; n: number }>(
        `SELECT t.id, t.name, count(*) AS n
           FROM tags t JOIN memo_tags mt ON mt.tag_id = t.id JOIN memos m ON m.id = mt.memo_id
          WHERE m.deleted_at IS NULL
          GROUP BY t.id
          ORDER BY n DESC, t.name`,
      )
      .map((r) => ({ id: r.id, name: r.name, count: Number(r.n) }));
  }

  // ───────────────────────── 검색 ─────────────────────────

  /**
   * 공백으로 나눈 조각이 모두 본문에 글자 그대로(대소문자 무시) 들어 있는 메모.
   * 3글자 이상 조각은 trigram 색인으로, 짧은 조각은 본문을 직접 훑어 찾는다.
   */
  search(query: string, opts: { limit?: number; tagId?: number | null } = {}): SearchHit[] {
    const terms = splitTerms(String(query ?? ''));
    if (!terms.length) return [];
    const limit = clampInt(opts.limit, 1, 200, 50);
    const rows = this.searchRows(terms, opts.tagId ?? null, limit);
    const hits = rows.filter((r) => containsAll(r.body, terms)).slice(0, limit);
    const tags = this.tagsFor(hits.map((r) => r.id));
    return hits.map((r) => {
      const ranges = findRanges(r.body, terms);
      return {
        id: r.id,
        title: r.title,
        firstLine: firstLine(r.body),
        segments: buildSnippet(r.body, ranges),
        matchCount: ranges.length,
        createdAt: r.created_at,
        updatedAt: r.updated_at,
        tags: tags.get(r.id) ?? [],
      };
    });
  }

  private searchRows(terms: string[], tagId: number | null, limit: number) {
    type R = { id: number; body: string; title: string | null; created_at: number; updated_at: number };
    const long = terms.filter((t) => cpLength(t) >= 3);
    const short = terms.filter((t) => cpLength(t) < 3);
    const build = (useFts: boolean) => {
      const params: SqlParam[] = [];
      let sql: string;
      const ftsTerms = useFts ? long : [];
      const scanTerms = useFts ? short : terms;
      if (ftsTerms.length) {
        sql = `SELECT m.id, m.body, m.title, m.created_at, m.updated_at
                 FROM memo_fts JOIN memos m ON m.id = memo_fts.rowid
                WHERE memo_fts MATCH ? AND m.deleted_at IS NULL`;
        params.push(ftsTerms.map((t) => `"${t.replaceAll('"', '""')}"`).join(' AND '));
      } else {
        sql = `SELECT m.id, m.body, m.title, m.created_at, m.updated_at FROM memos m WHERE m.deleted_at IS NULL`;
      }
      for (const t of scanTerms) {
        sql += ' AND instr(jot_fold(m.body), ?) > 0';
        params.push(fold(t));
      }
      if (tagId != null) {
        sql += ' AND EXISTS (SELECT 1 FROM memo_tags mt WHERE mt.memo_id = m.id AND mt.tag_id = ?)';
        params.push(tagId);
      }
      sql += ' ORDER BY m.updated_at DESC, m.id DESC LIMIT ?';
      params.push(limit * 2 + 10);
      return this.db.all<R>(sql, ...params);
    };
    try {
      return build(true);
    } catch {
      // 색인 질의가 실패해도 검색은 계속된다(전체 훑기).
      return build(false);
    }
  }

  // ───────────────────────── 초안 ─────────────────────────

  saveDraft(id: string, rawBody: string): Draft | null {
    if (!DRAFT_ID.test(String(id))) throw new RpcError('INVALID', '초안 식별자가 올바르지 않습니다.');
    const body = String(rawBody ?? '').replace(/\r\n?/g, '\n');
    if (isBlank(body)) {
      this.db.run('DELETE FROM drafts WHERE id = ?', id);
      return null;
    }
    const now = this.now();
    this.db.run(
      `INSERT INTO drafts (id, body, created_at, updated_at) VALUES (?, ?, ?, ?)
       ON CONFLICT (id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at`,
      id,
      body,
      now,
      now,
    );
    return this.getDraft(id);
  }

  getDraft(id: string): Draft | null {
    const r = this.db.get<{ id: string; body: string; created_at: number; updated_at: number }>(
      'SELECT id, body, created_at, updated_at FROM drafts WHERE id = ?',
      String(id),
    );
    return r ? { id: r.id, body: r.body, createdAt: r.created_at, updatedAt: r.updated_at } : null;
  }

  listDrafts(): Draft[] {
    return this.db
      .all<{ id: string; body: string; created_at: number; updated_at: number }>(
        'SELECT id, body, created_at, updated_at FROM drafts ORDER BY updated_at DESC',
      )
      .map((r) => ({ id: r.id, body: r.body, createdAt: r.created_at, updatedAt: r.updated_at }));
  }

  deleteDraft(id: string): void {
    this.db.run('DELETE FROM drafts WHERE id = ?', String(id));
  }

  // ───────────────────────── 설정 ─────────────────────────

  getSettings(): Settings {
    const row = this.db.get<{ value: string }>("SELECT value FROM settings WHERE key = 'app'");
    let stored: unknown = null;
    try {
      stored = row ? JSON.parse(row.value) : null;
    } catch {
      stored = null;
    }
    return mergeSettings(stored);
  }

  updateSettings(patch: SettingsPatch): Settings {
    const next = applyPatch(this.getSettings(), patch ?? {});
    this.db.run(
      "INSERT INTO settings (key, value) VALUES ('app', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
      JSON.stringify(next),
    );
    return next;
  }

  // ───────────────────────── AI 작업 큐 ─────────────────────────

  private enqueue(memoId: number, revision: number, notBefore: number) {
    this.db.run(
      `INSERT INTO ai_jobs (memo_id, revision, status, attempts, not_before, last_error, updated_at)
       VALUES (?, ?, 'pending', 0, ?, NULL, ?)
       ON CONFLICT (memo_id) DO UPDATE SET
         revision = excluded.revision, status = 'pending', attempts = 0,
         not_before = excluded.not_before, last_error = NULL, updated_at = excluded.updated_at`,
      memoId,
      revision,
      notBefore,
      this.now(),
    );
  }

  nextJob(now = this.now()): Job | null {
    const r = this.db.get<{ memo_id: number; revision: number; attempts: number }>(
      `SELECT j.memo_id, j.revision, j.attempts
         FROM ai_jobs j JOIN memos m ON m.id = j.memo_id
        WHERE j.status = 'pending' AND j.not_before <= ? AND m.deleted_at IS NULL AND m.revision = j.revision
        ORDER BY j.not_before, j.memo_id
        LIMIT 1`,
      now,
    );
    return r ? { memoId: r.memo_id, revision: r.revision, attempts: r.attempts } : null;
  }

  /** 다음 대기 작업이 실행 가능해지는 시각. */
  nextDueAt(): number | null {
    const r = this.db.get<{ t: number | null }>(
      `SELECT min(j.not_before) AS t FROM ai_jobs j JOIN memos m ON m.id = j.memo_id
        WHERE j.status = 'pending' AND m.deleted_at IS NULL`,
    );
    return r?.t ?? null;
  }

  markRunning(job: Job): boolean {
    return (
      this.db.run(
        "UPDATE ai_jobs SET status = 'running', updated_at = ? WHERE memo_id = ? AND revision = ? AND status = 'pending'",
        this.now(),
        job.memoId,
        job.revision,
      ).changes === 1
    );
  }

  /** 연결 문제: 시도 횟수를 올리지 않고 대기열로 돌린다. */
  requeue(job: Job, notBefore: number) {
    this.db.run(
      `UPDATE ai_jobs SET status = 'pending', not_before = ?, updated_at = ?
        WHERE memo_id = ? AND revision = ? AND status = 'running'`,
      notBefore,
      this.now(),
      job.memoId,
      job.revision,
    );
  }

  failJob(job: Job, error: string, final: boolean, notBefore: number) {
    this.db.run(
      `UPDATE ai_jobs SET status = ?, attempts = attempts + 1, last_error = ?, not_before = ?, updated_at = ?
        WHERE memo_id = ? AND revision = ? AND status = 'running'`,
      final ? 'failed' : 'pending',
      oneLine(error, 300),
      notBefore,
      this.now(),
      job.memoId,
      job.revision,
    );
  }

  resetRunning() {
    this.db.run("UPDATE ai_jobs SET status = 'pending' WHERE status = 'running'");
  }

  retryFailed(memoId?: number): number {
    if (memoId != null) {
      const m = this.db.get<{ revision: number }>('SELECT revision FROM memos WHERE id = ? AND deleted_at IS NULL', memoId);
      if (!m) throw new RpcError('NOT_FOUND', '메모를 찾을 수 없습니다.');
      this.enqueue(memoId, m.revision, 0);
      return 1;
    }
    return this.db.run(
      "UPDATE ai_jobs SET status = 'pending', attempts = 0, not_before = 0, last_error = NULL WHERE status = 'failed'",
    ).changes;
  }

  /** 대기 중인 작업을 지금 바로 실행 가능하게 당긴다(다시 시도 버튼). */
  expedite() {
    this.db.run("UPDATE ai_jobs SET not_before = 0 WHERE status = 'pending' AND not_before > ?", this.now());
  }

  reanalyzeAll(): number {
    const now = this.now();
    return this.db.run(
      `INSERT INTO ai_jobs (memo_id, revision, status, attempts, not_before, last_error, updated_at)
       SELECT id, revision, 'pending', 0, created_at, NULL, ? FROM memos WHERE deleted_at IS NULL
       ON CONFLICT (memo_id) DO UPDATE SET
         revision = excluded.revision, status = 'pending', attempts = 0,
         not_before = excluded.not_before, last_error = NULL, updated_at = excluded.updated_at`,
      now,
    ).changes;
  }

  jobCounts(): { pending: number; failed: number; running: number } {
    const rows = this.db.all<{ status: string; n: number }>(
      `SELECT j.status, count(*) AS n FROM ai_jobs j JOIN memos m ON m.id = j.memo_id
        WHERE m.deleted_at IS NULL GROUP BY j.status`,
    );
    const by = Object.fromEntries(rows.map((r) => [r.status, Number(r.n)]));
    return { pending: by.pending ?? 0, failed: by.failed ?? 0, running: by.running ?? 0 };
  }

  memoForAi(id: number): { id: number; body: string; revision: number; createdAt: number } | null {
    const r = this.db.get<{ id: number; body: string; revision: number; created_at: number }>(
      'SELECT id, body, revision, created_at FROM memos WHERE id = ? AND deleted_at IS NULL',
      id,
    );
    return r ? { id: r.id, body: r.body, revision: r.revision, createdAt: r.created_at } : null;
  }

  corpus(excludeId: number): CorpusMemo[] {
    return this.db
      .all<{ id: number; body: string; title: string | null; created_at: number }>(
        'SELECT id, body, title, created_at FROM memos WHERE deleted_at IS NULL AND id != ?',
        excludeId,
      )
      .map((r) => ({ id: r.id, body: r.body, title: r.title, createdAt: r.created_at }));
  }

  embeddings(model: string, excludeId: number): { memoId: number; vec: Float32Array }[] {
    return this.db
      .all<{ memo_id: number; vec: Uint8Array }>(
        `SELECT e.memo_id, e.vec FROM memo_embeddings e JOIN memos m ON m.id = e.memo_id
          WHERE e.model = ? AND m.deleted_at IS NULL AND e.memo_id != ?`,
        model,
        excludeId,
      )
      .map((r) => ({ memoId: r.memo_id, vec: bytesToVec(r.vec) }));
  }

  hiddenPartners(id: number): Set<number> {
    const rows = this.db.all<{ other: number }>(
      'SELECT CASE WHEN a = ? THEN b ELSE a END AS other FROM hidden_links WHERE a = ? OR b = ?',
      id,
      id,
      id,
    );
    return new Set(rows.map((r) => r.other));
  }

  tagNames(ids: number[]): Map<number, string[]> {
    const out = new Map<number, string[]>();
    for (const [id, tags] of this.tagsFor(ids)) out.set(id, tags.map((t) => t.name));
    return out;
  }

  topTagNames(limit = 60): string[] {
    return this.listTags()
      .slice(0, limit)
      .map((t) => t.name);
  }

  /**
   * 분석 결과를 한 트랜잭션으로 반영한다. 그사이 메모가 편집·삭제되었으면 아무것도 바꾸지 않는다.
   * AI 출처 정보만 갈아 끼우므로 몇 번을 다시 반영해도 결과가 같다.
   */
  applyAnalysis(job: Job, result: AnalysisResult): 'applied' | 'stale' {
    return this.db.tx(() => {
      const memo = this.db.get<{ revision: number; deleted_at: number | null; title_source: TitleSource }>(
        'SELECT revision, deleted_at, title_source FROM memos WHERE id = ?',
        job.memoId,
      );
      if (!memo || memo.deleted_at != null || memo.revision !== job.revision || result.revision !== job.revision) {
        this.db.run(
          "UPDATE ai_jobs SET status = 'pending' WHERE memo_id = ? AND revision = ? AND status = 'running'",
          job.memoId,
          job.revision,
        );
        return 'stale';
      }
      const now = this.now();
      if (memo.title_source !== 'user' && result.title) {
        this.db.run("UPDATE memos SET title = ?, title_source = 'ai' WHERE id = ?", result.title, job.memoId);
      }

      this.db.run("DELETE FROM memo_tags WHERE memo_id = ? AND source = 'ai'", job.memoId);
      const suppressed = new Set(
        this.db.all<{ norm: string }>('SELECT norm FROM tag_suppressions WHERE memo_id = ?', job.memoId).map((r) => r.norm),
      );
      for (const raw of result.tags) {
        const name = cleanTagName(raw);
        if (!name || suppressed.has(tagNorm(name))) continue;
        const tagId = this.ensureTag(name);
        this.db.run(
          `INSERT INTO memo_tags (memo_id, tag_id, source, created_at) VALUES (?, ?, 'ai', ?)
           ON CONFLICT (memo_id, tag_id) DO NOTHING`,
          job.memoId,
          tagId,
          now,
        );
      }

      this.db.run('DELETE FROM memo_links WHERE source_memo_id = ?', job.memoId);
      for (const rel of result.related) {
        if (rel.id === job.memoId) continue;
        const [a, b] = job.memoId < rel.id ? [job.memoId, rel.id] : [rel.id, job.memoId];
        if (!this.db.get('SELECT 1 FROM memos WHERE id = ? AND deleted_at IS NULL', rel.id)) continue;
        if (this.db.get('SELECT 1 FROM hidden_links WHERE a = ? AND b = ?', a, b)) continue;
        this.db.run(
          `INSERT INTO memo_links (a, b, source_memo_id, reason, created_at) VALUES (?, ?, ?, ?, ?)
           ON CONFLICT (a, b) DO UPDATE SET
             source_memo_id = excluded.source_memo_id, reason = excluded.reason, created_at = excluded.created_at`,
          a,
          b,
          job.memoId,
          rel.reason,
          now,
        );
      }

      if (result.embedding) {
        const { model, vec } = result.embedding;
        this.db.run(
          `INSERT INTO memo_embeddings (memo_id, revision, model, dim, vec) VALUES (?, ?, ?, ?, ?)
           ON CONFLICT (memo_id) DO UPDATE SET
             revision = excluded.revision, model = excluded.model, dim = excluded.dim, vec = excluded.vec`,
          job.memoId,
          job.revision,
          model,
          vec.length,
          new Uint8Array(vec.buffer, vec.byteOffset, vec.byteLength),
        );
      }

      this.db.run(
        `UPDATE ai_jobs SET status = 'done', attempts = 0, last_error = NULL, updated_at = ?
          WHERE memo_id = ? AND revision = ?`,
        now,
        job.memoId,
        job.revision,
      );
      this.dropOrphanTags();
      return 'applied';
    });
  }

  /** 내보내기용: 지우지 않은 모든 메모(오래된 순)와 태그. */
  exportRows(): { memo: Memo; tags: TagRef[] }[] {
    const rows = this.db.all<MemoRow>(`${MEMO_SELECT} WHERE m.deleted_at IS NULL ORDER BY m.created_at, m.id`);
    const tags = this.tagsFor(rows.map((r) => r.id));
    return rows.map((r) => {
      const t = tags.get(r.id) ?? [];
      return { memo: { ...this.summary(r, t), body: r.body, revision: r.revision }, tags: t };
    });
  }

  // ───────────────────────── 내부 ─────────────────────────

  private requireMemo(id: number) {
    if (!this.db.get('SELECT 1 FROM memos WHERE id = ? AND deleted_at IS NULL', id)) {
      throw new RpcError('NOT_FOUND', '메모를 찾을 수 없습니다.');
    }
  }

  private ensureTag(name: string): number {
    const norm = tagNorm(name);
    this.db.run('INSERT INTO tags (name, norm, created_at) VALUES (?, ?, ?) ON CONFLICT (norm) DO NOTHING', name, norm, this.now());
    return this.db.get<{ id: number }>('SELECT id FROM tags WHERE norm = ?', norm)!.id;
  }

  private dropOrphanTags() {
    this.db.run('DELETE FROM tags WHERE NOT EXISTS (SELECT 1 FROM memo_tags mt WHERE mt.tag_id = tags.id)');
  }

  private tagsFor(ids: number[]): Map<number, TagRef[]> {
    const map = new Map<number, TagRef[]>();
    if (!ids.length) return map;
    const rows = this.db.all<{ memo_id: number; id: number; name: string; source: TagSource }>(
      `SELECT mt.memo_id, t.id, t.name, mt.source
         FROM memo_tags mt JOIN tags t ON t.id = mt.tag_id
        WHERE mt.memo_id IN (SELECT value FROM json_each(?))
        ORDER BY mt.created_at, t.name`,
      JSON.stringify(ids),
    );
    for (const r of rows) {
      const list = map.get(r.memo_id) ?? [];
      list.push({ id: r.id, name: r.name, source: r.source });
      map.set(r.memo_id, list);
    }
    return map;
  }

  private summary(row: MemoRow, tags: TagRef[]): MemoSummary {
    let ai: MemoAiState = 'off';
    if (this.aiEnabled()) {
      const s = row.job_status;
      ai = s === 'pending' || s === 'running' || s === 'failed' ? s : 'done';
    }
    return {
      id: row.id,
      title: row.title,
      titleSource: row.title_source,
      preview: preview(row.body),
      createdAt: row.created_at,
      updatedAt: row.updated_at,
      tags,
      ai,
      relatedCount: Number(row.related_count),
    };
  }
}

function clampInt(v: unknown, min: number, max: number, fallback: number): number {
  const n = typeof v === 'number' && Number.isFinite(v) ? Math.trunc(v) : fallback;
  return Math.min(max, Math.max(min, n));
}

function bytesToVec(u8: Uint8Array): Float32Array {
  const copy = u8.slice();
  return new Float32Array(copy.buffer, copy.byteOffset, Math.floor(copy.byteLength / 4));
}
