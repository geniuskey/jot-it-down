import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import type { CoreEvent, RpcResponse, WindowSignal } from '@shared/types.ts';
import type { Bridge } from './bridge.ts';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
    /** 이벤트 통로가 준비되었는지(E2E 가 기다린다). */
    __jotReady?: boolean;
  }
}

export function isTauri(): boolean {
  return typeof window !== 'undefined' && window.__TAURI_INTERNALS__ !== undefined;
}

/**
 * 데스크톱 앱(Tauri)의 통로. 데이터는 rpc, 창 동작은 shell 명령으로 부른다(src-tauri/src/lib.rs).
 * core-event 는 모든 창에, window-signal 은 이 창에만 온다.
 */
export function createTauriBridge(): Bridge {
  const events = new Set<(e: CoreEvent) => void>();
  const signals = new Set<(s: WindowSignal) => void>();
  void Promise.all([
    listen<CoreEvent>('core-event', (e) => {
      for (const l of events) l(e.payload);
    }),
    getCurrentWebviewWindow().listen<WindowSignal>('window-signal', (e) => {
      for (const l of signals) l(e.payload);
    }),
  ]).then(() => {
    window.__jotReady = true;
  });

  const call = async (cmd: string, payload: Record<string, unknown>): Promise<RpcResponse<unknown>> => {
    try {
      return await invoke<RpcResponse<unknown>>(cmd, payload);
    } catch (e) {
      return { ok: false, error: { code: 'INTERNAL', message: String(e) } };
    }
  };

  return {
    rpc: (method, args) => call('rpc', { method, args: args ?? {} }),
    shell: (action, args) => call('shell', { action, args: args ?? {} }),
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
