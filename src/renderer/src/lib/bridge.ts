import type {
  CoreEvent,
  RpcArgs,
  RpcErrorCode,
  RpcMethod,
  RpcResponse,
  RpcResult,
  ShellAction,
  ShellActions,
  WindowSignal,
} from '@shared/types.ts';
import { createTauriBridge, isTauri } from './tauri-bridge.ts';
import { createWebBridge } from './web-bridge.ts';

export interface Bridge {
  rpc(method: string, args: unknown): Promise<RpcResponse<unknown>>;
  shell(action: string, args: unknown): Promise<RpcResponse<unknown>>;
  onEvent(cb: (e: CoreEvent) => void): () => void;
  onSignal(cb: (s: WindowSignal) => void): () => void;
}

export const params = new URLSearchParams(location.search);
export const view = (params.get('view') ?? 'main') as 'main' | 'capture' | 'search' | 'sticky';
export const platform = params.get('platform') ?? (/Mac/i.test(navigator.userAgent) ? 'darwin' : 'win32');
export const isMac = platform === 'darwin';
/** 브라우저 미리보기(창·단축키 없이 화면과 데이터만). */
export const isWeb = !isTauri();

const bridge: Bridge = isWeb ? createWebBridge(view) : createTauriBridge();

export class ApiError extends Error {
  code: RpcErrorCode;

  constructor(code: RpcErrorCode, message: string) {
    super(message);
    this.code = code;
  }
}

function unwrap<T>(r: RpcResponse<unknown>): T {
  if (r.ok) return r.value as T;
  throw new ApiError(r.error.code, r.error.message);
}

export async function rpc<M extends RpcMethod>(method: M, args: RpcArgs<M>): Promise<RpcResult<M>> {
  return unwrap<RpcResult<M>>(await bridge.rpc(method, args));
}

export async function shell<A extends ShellAction>(
  action: A,
  args: ShellActions[A]['args'],
): Promise<ShellActions[A]['result']> {
  return unwrap<ShellActions[A]['result']>(await bridge.shell(action, args));
}

export const onCoreEvent = (cb: (e: CoreEvent) => void) => bridge.onEvent(cb);
export const onSignal = (cb: (s: WindowSignal) => void) => bridge.onSignal(cb);

export function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}
