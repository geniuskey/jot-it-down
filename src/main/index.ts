import { join } from 'node:path';
import { app, BrowserWindow, dialog, globalShortcut, ipcMain, Menu, shell, type IpcMainInvokeEvent } from 'electron';
import { toErrorPayload } from '../core/errors.ts';
import { Core } from '../core/index.ts';
import { dateLocal } from '../core/text.ts';
import type { RpcResponse, ShellAction, ShortcutStatus, WindowSignal } from '../shared/types.ts';
import { createTray, updateTrayTooltip } from './tray.ts';
import { Windows } from './windows.ts';

// 데이터 위치: %APPDATA%\JotItDown (테스트·개발에서는 JOT_DATA_DIR 로 바꾼다)
const userData = process.env.JOT_DATA_DIR ?? join(app.getPath('appData'), 'JotItDown');
app.setPath('userData', userData);
app.setAppUserModelId('com.geniuskey.jotitdown');

const startHidden = process.argv.includes('--hidden');
let quitting = false;
let core: Core;
let windows: Windows;
let shortcutStatus: ShortcutStatus = {
  capture: { accelerator: '', registered: false },
  search: { accelerator: '', registered: false },
};

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', () => windows?.showMain({}));
  app.whenReady().then(start);
}

function log(msg: string) {
  console.log(`[jot] ${msg}`);
}

async function start() {
  core = new Core({ dataDir: join(userData, 'data'), version: app.getVersion(), log });
  windows = new Windows({ isQuitting: () => quitting });
  windows.createAll();

  core.on((event) => {
    windows.broadcast('core-event', event);
    if (event.type === 'settings-changed') {
      applyShortcuts();
      applyLoginItem();
    }
  });

  setupMenu();
  ipcMain.handle('rpc', (e, method: string, args: unknown) => guard(e, () => core.dispatch(method, args)));
  ipcMain.handle('shell', (e, action: ShellAction, args: Record<string, unknown>) => guard(e, () => shellAction(e, action, args ?? {})));

  applyShortcuts();
  applyLoginItem();
  createTray({
    openCapture: () => windows.openCapture(),
    openSearch: () => windows.openSearch(),
    showMain: () => windows.showMain({}),
    quit: () => quit(),
  });
  updateTrayTooltip(core.settings().shortcuts);

  if (!startHidden) windows.showMain({});

  if (process.env.JOT_E2E === '1') {
    (globalThis as Record<string, unknown>).__jot = {
      core,
      openCapture: (draftId?: string) => windows.openCapture(draftId),
      openSearch: () => windows.openSearch(),
      showMain: (memoId?: number) => windows.showMain({ memoId }),
      shortcutStatus: () => shortcutStatus,
    };
  }
}

/** 렌더러 요청을 감싸 오류를 { ok:false } 로 돌려준다. 앱 자신의 화면에서 온 요청만 받는다. */
async function guard(e: IpcMainInvokeEvent, fn: () => unknown): Promise<RpcResponse<unknown>> {
  if (!windows.isOwnFrame(e.senderFrame?.url ?? '')) {
    return { ok: false, error: { code: 'INVALID', message: '허용되지 않은 요청입니다.' } };
  }
  try {
    return { ok: true, value: (await fn()) ?? null };
  } catch (err) {
    log(`요청 실패: ${(err as Error)?.stack ?? err}`);
    return { ok: false, error: toErrorPayload(err) };
  }
}

async function shellAction(e: IpcMainInvokeEvent, action: ShellAction, args: Record<string, unknown>) {
  const sender = BrowserWindow.fromWebContents(e.sender);
  switch (action) {
    case 'hide':
      if (sender) windows.hide(sender);
      return null;
    case 'openCapture':
      windows.openCapture(typeof args.draftId === 'string' ? args.draftId : null);
      return null;
    case 'openSearch':
      windows.openSearch();
      return null;
    case 'openMain': {
      const signal: Omit<Extract<WindowSignal, { type: 'main-open' }>, 'type'> = {
        memoId: typeof args.memoId === 'number' ? args.memoId : null,
        query: typeof args.query === 'string' ? args.query : null,
        view: args.view === 'drafts' || args.view === 'settings' || args.view === 'help' ? args.view : null,
      };
      if (sender && sender !== windows.main) windows.hide(sender);
      windows.showMain(signal);
      return null;
    }
    case 'exportMarkdown':
      return exportMarkdown(sender, args.mode === 'folder' ? 'folder' : 'single');
    case 'shortcutStatus':
      return shortcutStatus;
    case 'openDataDir':
      await shell.openPath(core.dataDir);
      return null;
    case 'openExternal': {
      const url = typeof args.url === 'string' ? args.url : '';
      if (!/^(https?:|mailto:)/i.test(url)) throw new Error('http, https, mailto 주소만 열 수 있습니다.');
      await shell.openExternal(url);
      return null;
    }
    case 'quit':
      quit();
      return null;
    default:
      throw new Error(`알 수 없는 동작: ${action}`);
  }
}

async function exportMarkdown(win: BrowserWindow | null, mode: 'single' | 'folder') {
  const date = dateLocal(Date.now());
  let path: string;
  if (mode === 'single') {
    const opts = {
      title: 'Markdown 파일로 내보내기',
      defaultPath: join(app.getPath('documents'), `일단적어-${date}.md`),
      filters: [{ name: 'Markdown', extensions: ['md'] }],
    };
    const r = win ? await dialog.showSaveDialog(win, opts) : await dialog.showSaveDialog(opts);
    if (r.canceled || !r.filePath) return null;
    path = r.filePath;
  } else {
    const opts = {
      title: '메모별 파일을 만들 폴더 선택',
      defaultPath: app.getPath('documents'),
      properties: ['openDirectory', 'createDirectory'] as ('openDirectory' | 'createDirectory')[],
    };
    const r = win ? await dialog.showOpenDialog(win, opts) : await dialog.showOpenDialog(opts);
    if (r.canceled || !r.filePaths[0]) return null;
    path = join(r.filePaths[0], `일단적어-${date}`);
  }
  const result = await core.call('export.markdown', { mode, path });
  shell.showItemInFolder(result.path);
  return result;
}

function register(accelerator: string, fn: () => void): ShortcutStatus['capture'] {
  try {
    const ok = globalShortcut.register(accelerator, fn);
    return ok
      ? { accelerator, registered: true }
      : { accelerator, registered: false, error: '다른 프로그램이 이미 쓰고 있는 단축키입니다.' };
  } catch {
    return { accelerator, registered: false, error: '단축키 형식을 읽을 수 없습니다.' };
  }
}

function applyShortcuts() {
  globalShortcut.unregisterAll();
  const s = core.settings().shortcuts;
  shortcutStatus = {
    capture: register(s.capture, () => windows.openCapture()),
    search: register(s.search, () => windows.openSearch()),
  };
  for (const [name, st] of Object.entries(shortcutStatus)) {
    if (!st.registered) log(`단축키 등록 실패(${name} ${st.accelerator}): ${st.error}`);
  }
  updateTrayTooltip(s);
}

function applyLoginItem() {
  if (!app.isPackaged || process.platform !== 'win32') return;
  const exe = process.env.PORTABLE_EXECUTABLE_FILE ?? process.execPath;
  app.setLoginItemSettings({ openAtLogin: core.settings().launchAtLogin, path: exe, args: ['--hidden'] });
}

function setupMenu() {
  if (process.platform === 'darwin') {
    // macOS 는 메뉴가 있어야 복사·붙여넣기 단축키가 동작한다(개발용).
    Menu.setApplicationMenu(Menu.buildFromTemplate([{ role: 'appMenu' }, { role: 'editMenu' }, { role: 'viewMenu' }]));
  } else {
    Menu.setApplicationMenu(null);
  }
}

function quit() {
  quitting = true;
  app.quit();
}

app.on('before-quit', () => {
  quitting = true;
});

// 창을 모두 닫아도 트레이에서 계속 실행한다(단축키가 살아 있도록).
app.on('window-all-closed', () => {});

let closing = false;
app.on('will-quit', (e) => {
  globalShortcut.unregisterAll();
  if (!core || closing) return;
  closing = true;
  e.preventDefault();
  core
    .close()
    .catch((err) => log(`종료 중 오류: ${err}`))
    .finally(() => app.exit(0));
});
