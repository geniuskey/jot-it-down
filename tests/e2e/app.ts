import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { _electron as electron, type ElectronApplication, type Page } from '@playwright/test';

export interface Launched {
  app: ElectronApplication;
  main: Page;
  capture: Page;
  search: Page;
  dataDir: string;
}

export function newDataDir() {
  return mkdtempSync(join(tmpdir(), 'jot-e2e-'));
}

export async function launch(dataDir = newDataDir()): Promise<Launched> {
  const app = await electron.launch({
    args: ['.'],
    env: { ...process.env, JOT_DATA_DIR: dataDir, JOT_E2E: '1' },
  });
  const byView = async (view: string) => {
    for (let i = 0; i < 100; i++) {
      const p = app.windows().find((w) => w.url().includes(`view=${view}`));
      if (p) {
        await p.waitForLoadState('domcontentloaded');
        return p;
      }
      await new Promise((r) => setTimeout(r, 100));
    }
    throw new Error(`window ${view} not found`);
  };
  const [main, capture, search] = await Promise.all([byView('main'), byView('capture'), byView('search')]);
  return { app, main, capture, search, dataDir };
}

export async function visible(app: ElectronApplication, view: string): Promise<boolean> {
  return app.evaluate(({ BrowserWindow }, v) => {
    const w = BrowserWindow.getAllWindows().find((x) => x.webContents.getURL().includes(`view=${v}`));
    return !!w?.isVisible();
  }, view);
}

export async function jot<T = unknown>(app: ElectronApplication, fn: string, ...args: unknown[]): Promise<T> {
  return app.evaluate(
    (_e, [name, a]) => (globalThis as unknown as Record<string, Record<string, (...x: unknown[]) => unknown>>).__jot[name](...(a as unknown[])),
    [fn, args] as const,
  ) as Promise<T>;
}

export async function core<T = unknown>(app: ElectronApplication, method: string, args: unknown = {}): Promise<T> {
  return app.evaluate(
    (_e, [m, a]) => (globalThis as unknown as { __jot: { core: { dispatch: (m: string, a: unknown) => unknown } } }).__jot.core.dispatch(m, a),
    [method, args] as const,
  ) as Promise<T>;
}
