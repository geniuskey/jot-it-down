import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach } from 'vitest';
import { Core, type CoreOptions } from '../../src/core/index.ts';
import { grams } from '../../src/core/ai/candidates.ts';

const dirs: string[] = [];
const cores: Core[] = [];

afterEach(async () => {
  for (const c of cores.splice(0)) await c.close().catch(() => {});
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

export function tempDir(): string {
  const d = mkdtempSync(join(tmpdir(), 'jot-test-'));
  dirs.push(d);
  return d;
}

export class Clock {
  t = Date.UTC(2026, 11, 3, 5, 0, 0);
  now = () => this.t;
  tick(ms = 1000) {
    this.t += ms;
    return this.t;
  }
}

export function makeCore(opts: Partial<CoreOptions> = {}): Core {
  const core = new Core({ dataDir: opts.dataDir ?? tempDir(), startWorker: false, editSettleMs: 0, ...opts });
  cores.push(core);
  return core;
}

export function trackClose(core: Core) {
  const i = cores.indexOf(core);
  if (i >= 0) cores.splice(i, 1);
}

export interface ChatRequest {
  model: string;
  newMemo: string;
  candidates: { ref: number; text: string }[];
  existingTags: string[];
  raw: string;
}

export type ChatHandler = (req: ChatRequest) => unknown | Promise<unknown>;

/** 글자 조각을 해시한 결정적 임베딩: 겹치는 글자가 많을수록 가깝다. */
export function fakeEmbedding(text: string, dim = 64): number[] {
  const v = new Array(dim).fill(0);
  for (const g of grams(text)) {
    let h = 0;
    for (const ch of g) h = (h * 31 + ch.codePointAt(0)!) >>> 0;
    v[h % dim] += 1;
  }
  return v;
}

function parseUserPrompt(content: string): Omit<ChatRequest, 'model' | 'raw'> {
  const newMemo = content.split('<<<\n')[1]?.split('\n>>>')[0] ?? '';
  const tagLine = content.split('[기존 태그]')[1]?.split('\n')[1] ?? '';
  const existingTags = tagLine === '(아직 없음)' ? [] : tagLine.split(', ').filter(Boolean);
  const candidates = [...content.matchAll(/^#(\d+) \([^)]*\)(?: \[태그: [^\]]*\])? (.*)$/gm)].map((m) => ({ ref: Number(m[1]), text: m[2] }));
  return { newMemo, candidates, existingTags };
}

/** Ollama HTTP API 흉내. offline 이면 연결 거부처럼 실패한다. */
export class FakeOllama {
  offline = false;
  calls: string[] = [];
  chatHandler: ChatHandler = defaultChat;
  embedFails = false;

  fetch = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    this.calls.push(url);
    if (this.offline) {
      throw Object.assign(new TypeError('fetch failed'), { cause: { code: 'ECONNREFUSED' } });
    }
    const path = new URL(url).pathname;
    const body = init?.body ? JSON.parse(String(init.body)) : {};
    const json = (v: unknown, status = 200) =>
      new Response(JSON.stringify(v), { status, headers: { 'content-type': 'application/json' } });
    switch (path) {
      case '/api/version':
        return json({ version: 'fake-1.0' });
      case '/api/tags':
        return json({
          models: [
            { name: 'chat-model', size: 4e9, details: { family: 'qwen' } },
            { name: 'embed-model', size: 1e9, details: { family: 'qwen3' } },
          ],
        });
      case '/api/show':
        return json({ capabilities: body.model === 'embed-model' ? ['embedding'] : ['completion'] });
      case '/api/embed':
        if (this.embedFails) return json({ error: 'embedding failed' }, 500);
        return json({ embeddings: (body.input as string[]).map((t) => fakeEmbedding(t)) });
      case '/api/chat': {
        const user = (body.messages as { role: string; content: string }[]).find((m) => m.role === 'user')!.content;
        const parsed = parseUserPrompt(user);
        const out = await this.chatHandler({ model: body.model, raw: user, ...parsed });
        const content = typeof out === 'string' ? out : JSON.stringify(out);
        return json({ message: { role: 'assistant', content } });
      }
      default:
        return json({ error: 'not found' }, 404);
    }
  }) as typeof fetch;
}

/** 기본 응답: 첫 줄을 제목으로, '빈자리'가 함께 나오는 후보를 관련으로 고른다. */
export function defaultChat(req: ChatRequest) {
  const title = req.newMemo.split('\n')[0].slice(0, 20);
  const tags: string[] = [];
  if (/좌석|빈자리/.test(req.newMemo)) tags.push(req.existingTags.includes('좌석 배치') ? '좌석 배치' : '좌석배치');
  if (/반도체|카메라/.test(req.newMemo)) tags.push('장비');
  const judgments = req.candidates.map((c) =>
    /빈자리/.test(c.text) && /빈자리/.test(req.newMemo)
      ? { ref: c.ref, shared: '둘 다 빈자리를 써서 자리를 옮기는 방법', verdict: '관련' }
      : { ref: c.ref, shared: '없음', verdict: '무관' },
  );
  return { title, tags, judgments };
}

export function enableAi(core: Core, fake: FakeOllama, embed = true) {
  return core.call('settings.update', {
    ai: { enabled: true, baseUrl: 'http://studio.test:11434', chatModel: 'chat-model', embedModel: embed ? 'embed-model' : '' },
  });
}

export async function drain(core: Core, max = 50) {
  for (let i = 0; i < max; i++) {
    const r = await core.worker.runOnce();
    if (r === 'idle' || r === 'disabled' || r === 'offline') return r;
  }
  throw new Error('작업이 끝나지 않음');
}
