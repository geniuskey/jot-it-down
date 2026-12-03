import { mkdirSync } from 'node:fs';
import { isAbsolute, join } from 'node:path';
import type { AiTestResult, CoreEvent, RpcArgs, RpcMethod, RpcResult, Settings, SettingsPatch } from '../shared/types.ts';
import { OllamaClient } from './ai/ollama.ts';
import { AiWorker } from './ai/worker.ts';
import { Db } from './db.ts';
import { RpcError } from './errors.ts';
import { exportMarkdown } from './export.ts';
import { normalizeBaseUrl } from './settings.ts';
import { Store } from './store.ts';

export interface CoreOptions {
  dataDir: string;
  version?: string;
  fetch?: typeof fetch;
  now?: () => number;
  editSettleMs?: number;
  /** false 면 AI 작업자를 시작하지 않는다(테스트에서 runOnce 로 직접 돌린다). */
  startWorker?: boolean;
  log?: (msg: string) => void;
}

type Listener = (e: CoreEvent) => void;

/**
 * 앱의 모든 데이터 동작. Electron 메인 프로세스와 브라우저 미리보기 서버가 같은 것을 쓴다.
 */
export class Core {
  readonly store: Store;
  readonly worker: AiWorker;
  readonly dataDir: string;
  readonly dbPath: string;
  private db: Db;
  private version: string;
  private fetchImpl: typeof fetch;
  private listeners = new Set<Listener>();
  private settingsCache: Settings | null = null;

  constructor(opts: CoreOptions) {
    this.dataDir = opts.dataDir;
    this.version = opts.version ?? '0.0.0';
    this.fetchImpl = opts.fetch ?? globalThis.fetch;
    mkdirSync(this.dataDir, { recursive: true });
    this.dbPath = join(this.dataDir, 'jot.db');
    this.db = new Db(this.dbPath);
    this.store = new Store(this.db, {
      now: opts.now,
      aiEnabled: () => this.settings().ai.enabled,
      editSettleMs: opts.editSettleMs,
    });
    this.store.purgeDeleted();
    this.store.resetRunning();
    this.worker = new AiWorker({
      store: this.store,
      settings: () => this.settings(),
      emit: (e) => this.emit(e),
      fetch: this.fetchImpl,
      now: opts.now,
      log: opts.log,
    });
    if (opts.startWorker !== false) this.worker.start();
  }

  settings(): Settings {
    this.settingsCache ??= this.store.getSettings();
    return this.settingsCache;
  }

  on(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  emit(e: CoreEvent) {
    for (const l of this.listeners) {
      try {
        l(e);
      } catch {
        /* 듣는 쪽 오류는 무시 */
      }
    }
  }

  async call<M extends RpcMethod>(method: M, args: RpcArgs<M>): Promise<RpcResult<M>> {
    return (await this.dispatch(method, args)) as RpcResult<M>;
  }

  async dispatch(method: string, rawArgs: unknown): Promise<unknown> {
    const a = (rawArgs && typeof rawArgs === 'object' ? rawArgs : {}) as Record<string, unknown>;
    const s = this.store;
    switch (method as RpcMethod) {
      case 'memo.create': {
        const memo = s.createMemo(str(a.body, 'body'), optStr(a.draftId));
        this.emit({ type: 'memos-changed', ids: [memo.id] });
        if (a.draftId) this.emit({ type: 'drafts-changed' });
        this.worker.wake();
        this.emitAiStatus();
        return memo;
      }
      case 'memo.get':
        return s.getDetail(int(a.id, 'id'));
      case 'memo.update': {
        const memo = s.updateMemo(int(a.id, 'id'), str(a.body, 'body'));
        this.emit({ type: 'memos-changed', ids: [memo.id] });
        this.worker.wake();
        this.emitAiStatus();
        return memo;
      }
      case 'memo.delete': {
        const id = int(a.id, 'id');
        s.deleteMemo(id);
        this.emit({ type: 'memos-changed', ids: [id] });
        this.emitAiStatus();
        return null;
      }
      case 'memo.restore': {
        const id = int(a.id, 'id');
        s.restoreMemo(id);
        this.emit({ type: 'memos-changed', ids: [id] });
        this.worker.wake();
        this.emitAiStatus();
        return null;
      }
      case 'memo.list':
        return s.listMemos({ tagId: optInt(a.tagId), limit: optInt(a.limit) ?? undefined, offset: optInt(a.offset) ?? undefined });
      case 'memo.setTitle': {
        const memo = s.setTitle(int(a.id, 'id'), a.title == null ? null : str(a.title, 'title'));
        this.emit({ type: 'memos-changed', ids: [memo.id] });
        return memo;
      }
      case 'memo.addTag': {
        const memo = s.addTag(int(a.id, 'id'), str(a.name, 'name'));
        this.emit({ type: 'memos-changed', ids: [memo.id] });
        return memo;
      }
      case 'memo.removeTag': {
        const memo = s.removeTag(int(a.id, 'id'), int(a.tagId, 'tagId'));
        this.emit({ type: 'memos-changed', ids: [memo.id] });
        return memo;
      }
      case 'memo.hideRelated': {
        const id = int(a.id, 'id');
        const relatedId = int(a.relatedId, 'relatedId');
        s.hideRelated(id, relatedId);
        this.emit({ type: 'memos-changed', ids: [id, relatedId] });
        return null;
      }
      case 'search':
        return s.search(str(a.query, 'query'), { limit: optInt(a.limit) ?? undefined, tagId: optInt(a.tagId) });
      case 'tag.list':
        return s.listTags();
      case 'draft.save': {
        const d = s.saveDraft(str(a.id, 'id'), str(a.body, 'body'));
        this.emit({ type: 'drafts-changed' });
        return d;
      }
      case 'draft.get':
        return s.getDraft(str(a.id, 'id'));
      case 'draft.list':
        return s.listDrafts();
      case 'draft.delete':
        s.deleteDraft(str(a.id, 'id'));
        this.emit({ type: 'drafts-changed' });
        return null;
      case 'settings.get':
        return this.settings();
      case 'settings.update': {
        const before = this.settings();
        const next = s.updateSettings(a as SettingsPatch);
        this.settingsCache = next;
        this.emit({ type: 'settings-changed', settings: next });
        if (JSON.stringify(before.ai) !== JSON.stringify(next.ai)) {
          this.worker.settingsChanged();
          if (before.ai.enabled !== next.ai.enabled) this.emit({ type: 'memos-changed' });
        }
        return next;
      }
      case 'ai.status':
        return this.worker.status();
      case 'ai.test':
        return this.testOllama(str(a.baseUrl, 'baseUrl'));
      case 'ai.retry': {
        const id = optInt(a.id);
        const st = this.worker.retry(id ?? undefined);
        this.emit({ type: 'memos-changed', ids: id != null ? [id] : undefined });
        return st;
      }
      case 'ai.reanalyzeAll':
        return this.worker.reanalyzeAll();
      case 'export.markdown': {
        const mode = a.mode === 'folder' ? 'folder' : 'single';
        const path = str(a.path, 'path');
        if (!isAbsolute(path)) throw new RpcError('INVALID', '내보낼 위치가 올바르지 않습니다.');
        return exportMarkdown(s, mode, path);
      }
      case 'app.info':
        return { version: this.version, dataDir: this.dataDir, dbPath: this.dbPath, memoCount: s.memoCount() };
      default:
        throw new RpcError('INVALID', `알 수 없는 요청: ${method}`);
    }
  }

  private emitAiStatus() {
    this.emit({ type: 'ai-status', status: this.worker.status() });
  }

  async testOllama(rawUrl: string): Promise<AiTestResult> {
    let baseUrl: string;
    try {
      baseUrl = normalizeBaseUrl(rawUrl);
    } catch (e) {
      return { ok: false, models: [], error: (e as Error).message };
    }
    const client = new OllamaClient(baseUrl, this.fetchImpl);
    try {
      const version = await client.version();
      const models = await client.models();
      return { ok: true, version, models };
    } catch (e) {
      return { ok: false, models: [], error: (e as Error).message };
    }
  }

  async close() {
    await this.worker.stop();
    this.db.close();
  }
}

function str(v: unknown, name: string): string {
  if (typeof v !== 'string') throw new RpcError('INVALID', `${name} 값이 필요합니다.`);
  return v;
}

function optStr(v: unknown): string | null {
  return typeof v === 'string' && v ? v : null;
}

function int(v: unknown, name: string): number {
  const n = typeof v === 'number' ? v : Number(v);
  if (!Number.isInteger(n)) throw new RpcError('INVALID', `${name} 값이 올바르지 않습니다.`);
  return n;
}

function optInt(v: unknown): number | null {
  if (v == null || v === '') return null;
  const n = typeof v === 'number' ? v : Number(v);
  return Number.isInteger(n) ? n : null;
}

export { RpcError };
