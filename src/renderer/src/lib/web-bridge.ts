import type { CoreEvent, RpcResponse, WindowSignal } from '@shared/types.ts';
import type { Bridge } from './bridge.ts';

/**
 * 브라우저 미리보기용 통로: 같은 core 를 HTTP 로 부른다(crates/jot-preview).
 * 창 동작은 주소를 바꿔 흉내 낸다.
 */
export function createWebBridge(view: string): Bridge {
  const events = new Set<(e: CoreEvent) => void>();
  const signals = new Set<(s: WindowSignal) => void>();
  const source = new EventSource('/api/events');
  source.onmessage = (m) => {
    const e = JSON.parse(m.data) as CoreEvent;
    for (const l of events) l(e);
  };

  const post = async (path: string, body: unknown): Promise<RpcResponse<unknown>> => {
    try {
      const res = await fetch(path, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(body),
      });
      return (await res.json()) as RpcResponse<unknown>;
    } catch (e) {
      return { ok: false, error: { code: 'INTERNAL', message: `미리보기 서버에 연결할 수 없습니다: ${e}` } };
    }
  };
  const go = (q: Record<string, string | number | null | undefined>) => {
    const p = new URLSearchParams();
    for (const [k, v] of Object.entries(q)) if (v != null && v !== '') p.set(k, String(v));
    location.href = `?${p}`;
  };
  const ok = (value: unknown = null): RpcResponse<unknown> => ({ ok: true, value });

  // 주소에 담긴 신호를 화면이 뜬 뒤 흉내 낸다.
  const url = new URLSearchParams(location.search);
  setTimeout(() => {
    let s: WindowSignal | null = null;
    if (view === 'capture') s = { type: 'capture-open', draftId: url.get('draft'), fresh: true };
    else if (view === 'search') s = { type: 'search-open' };
    else if (url.get('memo') || url.get('q') || url.get('panel')) {
      s = {
        type: 'main-open',
        memoId: url.get('memo') ? Number(url.get('memo')) : null,
        query: url.get('q'),
        view: (url.get('panel') as 'drafts' | 'settings' | 'help' | null) ?? null,
      };
    }
    if (s) for (const l of signals) l(s);
  }, 50);

  return {
    rpc: (method, args) => post('/api/rpc', { method, args }),
    async shell(action, rawArgs) {
      const args = (rawArgs ?? {}) as Record<string, unknown>;
      switch (action) {
        case 'hide':
          go({ view: 'main' });
          return ok();
        case 'openCapture':
          go({ view: 'capture', draft: args.draftId as string });
          return ok();
        case 'openSearch':
          go({ view: 'search' });
          return ok();
        case 'openMain':
          go({ view: 'main', memo: args.memoId as number, q: args.query as string, panel: args.view as string });
          return ok();
        case 'exportMarkdown':
          if (args.mode === 'folder') {
            return { ok: false, error: { code: 'INVALID', message: '미리보기에서는 파일 하나로만 내보낼 수 있습니다.' } };
          }
          location.href = '/api/export';
          return ok({ path: '브라우저 다운로드', count: -1 });
        case 'openExternal':
          if (typeof args.url === 'string' && /^(https?:|mailto:)/i.test(args.url)) window.open(args.url, '_blank', 'noopener');
          return ok();
        case 'newSticky':
          go({ view: 'sticky', color: args.color as string });
          return ok();
        case 'openSticky': {
          const r = await post('/api/rpc', { method: 'sticky.open', args: { memoId: args.memoId } });
          if (!r.ok) return r;
          go({ view: 'sticky', memo: args.memoId as number });
          return ok();
        }
        case 'stickyCreate': {
          // 창이 없으니 자리 없이 만들고, 주소에 메모 번호를 남긴다(다시 열어도 같은 메모).
          const r = await post('/api/rpc', { method: 'sticky.create', args });
          if (r.ok) {
            const p = new URLSearchParams(location.search);
            p.set('memo', String((r.value as { id: number }).id));
            history.replaceState(null, '', `?${p}`);
          }
          return r;
        }
        case 'stickyClose': {
          const memo = Number(new URLSearchParams(location.search).get('memo'));
          if (memo) await post('/api/rpc', { method: 'sticky.update', args: { memoId: memo, open: false } });
          go({ view: 'main', memo: memo || null });
          return ok();
        }
        case 'stickyOnTop': {
          const memo = Number(new URLSearchParams(location.search).get('memo'));
          if (memo) return post('/api/rpc', { method: 'sticky.update', args: { memoId: memo, onTop: args.onTop } }).then(() => ok());
          return ok();
        }
        case 'shortcutStatus': {
          const note = { registered: false, error: '브라우저 미리보기에서는 전역 단축키를 쓸 수 없습니다.' };
          return ok({ capture: { accelerator: '', ...note }, search: { accelerator: '', ...note } });
        }
        default:
          return ok();
      }
    },
    onEvent(cb) {
      events.add(cb);
      return () => events.delete(cb);
    },
    onSignal(cb) {
      signals.add(cb);
      return () => signals.delete(cb);
    },
  };
}
