import type { RpcErrorCode, RpcErrorPayload } from '../shared/types.ts';

export class RpcError extends Error {
  readonly code: RpcErrorCode;

  constructor(code: RpcErrorCode, message: string) {
    super(message);
    this.code = code;
  }
}

export function toErrorPayload(e: unknown): RpcErrorPayload {
  if (e instanceof RpcError) return { code: e.code, message: e.message };
  const message = e instanceof Error ? e.message : String(e);
  return { code: 'INTERNAL', message };
}
