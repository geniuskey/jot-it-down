// 실제 데스크톱 앱(Tauri)을 띄우고 Playwright 로 창마다 붙는다.
// Windows 의 WebView2 는 원격 디버깅(CDP)을 열 수 있어서, 앱을 JOT_E2E=1 로 실행하면
// 창 셋(main·capture·search)이 CDP 페이지로 보인다. 창 동작은 앱의 e2e_hook 명령으로 한다.
//
//   npm run test:e2e        (Windows 전용: 빌드한 뒤 target/release/jot-it-down.exe 를 띄운다)
//   JOT_APP=<exe 경로>       다른 실행 파일로 돌릴 때
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium, type Browser, type Page } from '@playwright/test';

export const supported = process.platform === 'win32';
const shots = 'test-results/screens';

type TauriWindow = { __TAURI_INTERNALS__: { invoke: (cmd: string, args: Record<string, unknown>) => Promise<unknown> } };

function appExe(): string {
  if (process.env.JOT_APP) return process.env.JOT_APP;
  // tauri build 는 실행 파일 이름을 mainBinaryName(JotItDown)으로 바꾼다. cargo 로만 빌드하면 원래 이름이다.
  const exe = process.platform === 'win32' ? '.exe' : '';
  for (const dir of ['release', 'debug']) {
    for (const name of ['JotItDown', 'jot-it-down']) {
      const p = join('target', dir, name + exe);
      if (existsSync(p)) return p;
    }
  }
  throw new Error('앱 실행 파일이 없습니다. npm run test:e2e 로 빌드부터 하세요.');
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 띄운 앱. 데이터·창 요청은 main 창에서 Tauri invoke 로 보낸다. */
export class App {
  readonly proc: ChildProcess;
  readonly browser: Browser;
  readonly page: Page;

  constructor(proc: ChildProcess, browser: Browser, page: Page) {
    this.proc = proc;
    this.browser = browser;
    this.page = page;
  }

  invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
    return this.page.evaluate(
      ([c, a]) => (window as unknown as TauriWindow).__TAURI_INTERNALS__.invoke(c, a),
      [cmd, args] as const,
    ) as Promise<T>;
  }

  /** 앱을 끝낸다(트레이의 '종료'와 같은 경로). 끝나지 않으면 강제로 끈다. */
  async close() {
    const exited = new Promise<void>((r) => {
      if (this.proc.exitCode != null) r();
      else this.proc.once('exit', () => r());
    });
    await this.invoke('e2e_hook', { action: 'quit', args: {} }).catch(() => {});
    await Promise.race([exited, sleep(10_000)]);
    if (this.proc.exitCode == null) this.proc.kill();
    await this.browser.close().catch(() => {});
  }
}

export interface Launched {
  app: App;
  main: Page;
  capture: Page;
  search: Page;
  dataDir: string;
}

export function newDataDir() {
  return mkdtempSync(join(tmpdir(), 'jot-e2e-'));
}

let nextPort = 9300 + Math.floor(Math.random() * 400);

export async function launch(dataDir = newDataDir()): Promise<Launched> {
  const port = nextPort++;
  const proc = spawn(appExe(), [], {
    env: { ...process.env, JOT_DATA_DIR: dataDir, JOT_E2E: '1', JOT_CDP_PORT: String(port) },
    stdio: ['ignore', 'inherit', 'inherit'],
  });
  const endpoint = `http://127.0.0.1:${port}`;
  for (let i = 0; ; i++) {
    if (proc.exitCode != null) throw new Error(`앱이 바로 끝났습니다(코드 ${proc.exitCode}).`);
    try {
      if ((await fetch(`${endpoint}/json/version`)).ok) break;
    } catch {
      /* 아직 뜨는 중 */
    }
    if (i > 150) throw new Error('WebView2 원격 디버깅 포트가 열리지 않았습니다.');
    await sleep(200);
  }
  const browser = await chromium.connectOverCDP(endpoint);
  const byView = async (view: string) => {
    for (let i = 0; i < 150; i++) {
      for (const ctx of browser.contexts()) {
        const p = ctx.pages().find((x) => x.url().includes(`view=${view}`));
        if (p) {
          await p.waitForLoadState('domcontentloaded');
          await p.waitForFunction(() => window.__jotReady === true);
          return p;
        }
      }
      await sleep(100);
    }
    throw new Error(`window ${view} not found`);
  };
  const [main, capture, search] = await Promise.all([byView('main'), byView('capture'), byView('search')]);
  return { app: new App(proc, browser, main), main, capture, search, dataDir };
}

/** 앱의 E2E 통로. openCapture(draftId?) · openSearch() · showMain(memoId) · shortcutStatus() · close(view) · opened() */
export async function jot<T = unknown>(app: App, action: string, ...args: unknown[]): Promise<T> {
  const named: Record<string, unknown> =
    action === 'openCapture' ? { draftId: args[0] ?? null }
    : action === 'showMain' ? { memoId: args[0] ?? null }
    : action === 'close' || action === 'visible' ? { view: args[0] }
    : {};
  return app.invoke<T>('e2e_hook', { action, args: named });
}

export async function visible(app: App, view: string): Promise<boolean> {
  return jot<boolean>(app, 'visible', view);
}

/** core 요청(화면과 같은 rpc 통로). 실패하면 던진다. */
export async function core<T = unknown>(app: App, method: string, args: unknown = {}): Promise<T> {
  const r = await app.invoke<{ ok: boolean; value?: T; error?: { message: string } }>('rpc', { method, args });
  if (!r.ok) throw new Error(r.error?.message ?? 'rpc 실패');
  return r.value as T;
}

/** 화면 사진. 숨은 창 등으로 찍지 못해도 시험은 계속한다. */
export async function shot(page: Page, name: string) {
  mkdirSync(shots, { recursive: true });
  await page.screenshot({ path: `${shots}/${name}.png`, timeout: 5_000 }).catch((e) => console.warn(`screenshot ${name}: ${e}`));
}

/** 나중에 생긴 창(스티커 등)의 페이지. 주소가 `match` 에 맞는 것을 기다린다. */
export async function waitPage(app: App, match: (url: string) => boolean, timeout = 15_000): Promise<Page> {
  const until = Date.now() + timeout;
  while (Date.now() < until) {
    for (const ctx of app.browser.contexts()) {
      const p = ctx.pages().find((x) => !x.isClosed() && match(x.url()));
      if (p) {
        await p.waitForLoadState('domcontentloaded');
        await p.waitForFunction(() => window.__jotReady === true);
        return p;
      }
    }
    await sleep(100);
  }
  throw new Error('기다린 창이 뜨지 않았습니다.');
}

type StickyWin = { label: string; memoId: number | null };

/** 떠 있는 스티커 창(앱이 아는 것). */
export function stickyWindows(app: App): Promise<StickyWin[]> {
  return app.invoke<StickyWin[]>('e2e_hook', { action: 'stickies', args: {} });
}
