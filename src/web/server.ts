// 브라우저 미리보기: 같은 core 를 HTTP 로 열어 화면을 확인한다(창·전역 단축키·트레이는 없음).
//   npm run preview:web   → http://127.0.0.1:4310
import { readFile } from 'node:fs/promises';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import { extname, join, normalize, sep } from 'node:path';
import { toErrorPayload } from '../core/errors.ts';
import { renderSingle } from '../core/export.ts';
import { Core } from '../core/index.ts';
import { dateLocal } from '../core/text.ts';

const port = Number(process.env.PORT ?? 4310);
const host = process.env.HOST ?? '127.0.0.1';
const root = join(import.meta.dirname, '..', '..', 'out', 'renderer');
const dataDir = process.env.JOT_DATA_DIR ?? join(import.meta.dirname, '..', '..', '.data', 'web-preview');

const core = new Core({ dataDir, version: 'web-preview', log: (m) => console.log(`[core] ${m}`) });
const clients = new Set<ServerResponse>();
core.on((e) => {
  const line = `data: ${JSON.stringify(e)}\n\n`;
  for (const c of clients) c.write(line);
});

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.png': 'image/png',
  '.svg': 'image/svg+xml',
};

// 미리보기에서는 서버 파일 시스템에 쓰는 요청을 막는다.
const BLOCKED = new Set(['export.markdown']);

function readBody(req: IncomingMessage, limit = 2_000_000): Promise<string> {
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks: Buffer[] = [];
    req.on('data', (c: Buffer) => {
      size += c.length;
      if (size > limit) reject(new Error('요청이 너무 큽니다.'));
      else chunks.push(c);
    });
    req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    req.on('error', reject);
  });
}

function json(res: ServerResponse, value: unknown, status = 200) {
  res.writeHead(status, { 'content-type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify(value));
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? '/', 'http://localhost');
  try {
    if (req.method === 'POST' && url.pathname === '/api/rpc') {
      const { method, args } = JSON.parse(await readBody(req)) as { method: string; args: unknown };
      if (BLOCKED.has(method)) return json(res, { ok: false, error: { code: 'INVALID', message: '미리보기에서는 쓸 수 없습니다.' } });
      try {
        return json(res, { ok: true, value: (await core.dispatch(method, args)) ?? null });
      } catch (e) {
        return json(res, { ok: false, error: toErrorPayload(e) });
      }
    }
    if (url.pathname === '/api/events') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache', connection: 'keep-alive' });
      res.write(': ok\n\n');
      clients.add(res);
      const ping = setInterval(() => res.write(': ping\n\n'), 25_000);
      req.on('close', () => {
        clearInterval(ping);
        clients.delete(res);
      });
      return;
    }
    if (url.pathname === '/api/export') {
      const name = encodeURIComponent(`일단적어-${dateLocal(Date.now())}.md`);
      res.writeHead(200, {
        'content-type': 'text/markdown; charset=utf-8',
        'content-disposition': `attachment; filename*=UTF-8''${name}`,
      });
      return res.end(renderSingle(core.store.exportRows(), Date.now()));
    }
    const rel = normalize(decodeURIComponent(url.pathname)).replace(/^([/\\])+/, '') || 'index.html';
    const file = join(root, rel);
    if (!file.startsWith(root + sep) && file !== root) return json(res, { error: 'not found' }, 404);
    const body = await readFile(file).catch(() => null);
    if (!body) return json(res, { error: 'not found' }, 404);
    res.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' });
    res.end(body);
  } catch (e) {
    json(res, { ok: false, error: toErrorPayload(e) }, 500);
  }
});

server.listen(port, host, () => {
  console.log(`일단적어 미리보기: http://${host}:${port}/  (데이터: ${dataDir})`);
});

const stop = async () => {
  server.close();
  await core.close();
  process.exit(0);
};
process.on('SIGINT', stop);
process.on('SIGTERM', stop);
