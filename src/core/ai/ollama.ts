import type { OllamaModel } from '../../shared/types.ts';

export type OllamaErrorKind = 'connection' | 'timeout' | 'model' | 'http' | 'parse';

export class OllamaError extends Error {
  readonly kind: OllamaErrorKind;

  constructor(kind: OllamaErrorKind, message: string) {
    super(message);
    this.kind = kind;
  }
}

export interface ChatMessage {
  role: 'system' | 'user' | 'assistant';
  content: string;
}

type FetchFn = typeof fetch;

function causeOf(e: unknown): string {
  const err = e as { cause?: { code?: string; message?: string }; message?: string };
  return err?.cause?.code ?? err?.cause?.message ?? err?.message ?? String(e);
}

/**
 * Ollama HTTP API 의 얇은 클라이언트. 메모 데이터는 사용자가 설정한 baseUrl 로만 보낸다.
 */
export class OllamaClient {
  readonly baseUrl: string;
  private fetchImpl: FetchFn;

  private signal: AbortSignal | undefined;

  constructor(baseUrl: string, fetchImpl: FetchFn = globalThis.fetch, signal?: AbortSignal) {
    this.baseUrl = baseUrl.replace(/\/+$/, '');
    this.fetchImpl = fetchImpl;
    this.signal = signal;
  }

  private async request<T>(path: string, body: unknown, timeoutMs: number): Promise<T> {
    let res: Response;
    let text: string;
    try {
      res = await this.fetchImpl(this.baseUrl + path, {
        method: body === undefined ? 'GET' : 'POST',
        headers: body === undefined ? undefined : { 'content-type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: this.signal ? AbortSignal.any([this.signal, AbortSignal.timeout(timeoutMs)]) : AbortSignal.timeout(timeoutMs),
      });
      text = await res.text();
    } catch (e) {
      const name = (e as Error)?.name;
      if (this.signal?.aborted) throw new OllamaError('timeout', '작업을 멈췄습니다.');
      if (name === 'TimeoutError' || name === 'AbortError') {
        throw new OllamaError('timeout', `Ollama 응답이 ${Math.round(timeoutMs / 1000)}초 안에 오지 않았습니다.`);
      }
      throw new OllamaError('connection', `Ollama(${this.baseUrl})에 연결할 수 없습니다 (${causeOf(e)}).`);
    }
    if (!res.ok) {
      let msg = text;
      try {
        msg = (JSON.parse(text) as { error?: string }).error ?? text;
      } catch {
        /* 본문이 JSON 이 아님 */
      }
      msg = msg.slice(0, 300);
      if (res.status === 404) throw new OllamaError('model', `모델을 찾을 수 없습니다: ${msg}`);
      if (res.status >= 500) throw new OllamaError('http', `Ollama 서버 오류 ${res.status}: ${msg}`);
      throw new OllamaError('model', `Ollama 요청 오류 ${res.status}: ${msg}`);
    }
    try {
      return JSON.parse(text) as T;
    } catch {
      throw new OllamaError('parse', 'Ollama 응답을 읽을 수 없습니다.');
    }
  }

  async version(): Promise<string> {
    const r = await this.request<{ version?: string }>('/api/version', undefined, 5_000);
    return r.version ?? '?';
  }

  /** 설치된 모델 목록. 임베딩 모델 여부는 /api/show 의 capabilities 로 가린다. */
  async models(): Promise<OllamaModel[]> {
    const r = await this.request<{ models?: { name: string; size?: number; details?: { family?: string } }[] }>(
      '/api/tags',
      undefined,
      8_000,
    );
    const list = r.models ?? [];
    return Promise.all(
      list.map(async (m) => {
        let embedding = /embed|bge|e5-|minilm|gte-/i.test(m.name) || /bert/i.test(m.details?.family ?? '');
        try {
          const show = await this.request<{ capabilities?: string[] }>('/api/show', { model: m.name }, 5_000);
          if (Array.isArray(show.capabilities)) {
            embedding = show.capabilities.includes('embedding') && !show.capabilities.includes('completion');
          }
        } catch {
          /* 이름으로 짐작한 값을 쓴다 */
        }
        return { name: m.name, sizeGb: Math.round(((m.size ?? 0) / 1e9) * 10) / 10, embedding };
      }),
    );
  }

  async embed(model: string, input: string[]): Promise<number[][]> {
    const r = await this.request<{ embeddings?: number[][] }>('/api/embed', { model, input, truncate: true }, 120_000);
    if (!Array.isArray(r.embeddings) || r.embeddings.length !== input.length) {
      throw new OllamaError('parse', '임베딩 응답 형식이 올바르지 않습니다.');
    }
    return r.embeddings;
  }

  async chat(model: string, messages: ChatMessage[], format: object, options: Record<string, unknown> = {}): Promise<string> {
    const body: Record<string, unknown> = {
      model,
      messages,
      format,
      options,
      stream: false,
      think: false,
      keep_alive: '30m',
    };
    type ChatResponse = { message?: { content?: string } };
    let r: ChatResponse;
    try {
      r = await this.request<ChatResponse>('/api/chat', body, 300_000);
    } catch (e) {
      // 오래된 Ollama 는 think 옵션을 모를 수 있다.
      if (e instanceof OllamaError && e.kind === 'model' && /think/i.test(e.message)) {
        delete body.think;
        r = await this.request<ChatResponse>('/api/chat', body, 300_000);
      } else {
        throw e;
      }
    }
    const content = r.message?.content;
    if (typeof content !== 'string') throw new OllamaError('parse', '모델 응답이 비어 있습니다.');
    return content;
  }
}
