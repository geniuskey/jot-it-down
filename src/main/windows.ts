import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { BrowserWindow, nativeTheme, screen, shell, type BrowserWindowConstructorOptions } from 'electron';
import appIcon from '../../resources/icon.png?asset';
import type { WindowSignal } from '../shared/types.ts';

type View = 'main' | 'capture' | 'search';

const here = import.meta.dirname;
const devUrl = process.env.ELECTRON_RENDERER_URL;
const rendererFile = join(here, '../renderer/index.html');

function background() {
  return nativeTheme.shouldUseDarkColors ? '#1c1b19' : '#f7f6f2';
}

/**
 * 창 세 개를 미리 만들어 숨겨 둔다: 단축키를 누르면 바로 보이도록.
 * - capture: 빈 입력창(테두리 없음, 항상 위)
 * - search: 검색 팔레트(포커스를 잃으면 숨김)
 * - main: 최근 메모·편집·설정
 */
export class Windows {
  main!: BrowserWindow;
  capture!: BrowserWindow;
  search!: BrowserWindow;
  private isQuitting: () => boolean;

  constructor(opts: { isQuitting: () => boolean }) {
    this.isQuitting = opts.isQuitting;
  }

  private webPreferences(): BrowserWindowConstructorOptions['webPreferences'] {
    return {
      preload: join(here, '../preload/index.cjs'),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      spellcheck: false,
      backgroundThrottling: false,
    };
  }

  private create(view: View, opts: BrowserWindowConstructorOptions): BrowserWindow {
    const win = new BrowserWindow({
      show: false,
      backgroundColor: background(),
      icon: appIcon,
      webPreferences: this.webPreferences(),
      ...opts,
    });
    const query = { view, platform: process.platform };
    if (devUrl) void win.loadURL(`${devUrl}?${new URLSearchParams(query)}`);
    else void win.loadFile(rendererFile, { query });

    // 앱 화면 밖으로 이동하거나 새 창을 여는 것을 막고, 링크는 기본 브라우저로 연다.
    win.webContents.setWindowOpenHandler(({ url }) => {
      if (/^https?:\/\//i.test(url)) void shell.openExternal(url);
      return { action: 'deny' };
    });
    win.webContents.on('will-navigate', (e, url) => {
      if (!this.isOwnFrame(url)) e.preventDefault();
    });
    if (devUrl || process.env.JOT_DEVTOOLS === '1') {
      win.webContents.on('before-input-event', (_e, input) => {
        if (input.type === 'keyDown' && (input.key === 'F12' || (input.control && input.shift && input.key === 'I'))) {
          win.webContents.toggleDevTools();
        }
      });
    }
    return win;
  }

  createAll() {
    this.main = this.create('main', {
      width: 1120,
      height: 740,
      minWidth: 760,
      minHeight: 480,
      title: '일단적어',
      autoHideMenuBar: true,
    });
    this.main.on('close', (e) => {
      if (!this.isQuitting()) {
        e.preventDefault();
        this.main.hide();
      }
    });

    this.capture = this.create('capture', {
      width: 620,
      height: 360,
      minWidth: 420,
      minHeight: 220,
      title: '새 메모',
      frame: false,
      alwaysOnTop: true,
      skipTaskbar: true,
      fullscreenable: false,
      maximizable: false,
      minimizable: false,
    });
    // 닫기(Alt+F4 포함)는 화면에 알려 초안을 먼저 저장하게 한 뒤 숨긴다.
    this.capture.on('close', (e) => {
      if (!this.isQuitting()) {
        e.preventDefault();
        this.signal(this.capture, { type: 'capture-close-requested' });
      }
    });

    this.search = this.create('search', {
      width: 700,
      height: 500,
      minWidth: 480,
      minHeight: 300,
      title: '검색',
      frame: false,
      alwaysOnTop: true,
      skipTaskbar: true,
      fullscreenable: false,
      maximizable: false,
      minimizable: false,
    });
    this.search.on('close', (e) => {
      if (!this.isQuitting()) {
        e.preventDefault();
        this.search.hide();
      }
    });
    this.search.on('blur', () => {
      if (!this.search.webContents.isDevToolsOpened() && process.env.JOT_E2E !== '1') this.search.hide();
    });
  }

  isOwnFrame(url: string): boolean {
    if (devUrl) return url.startsWith(devUrl);
    return url.startsWith(pathToFileURL(rendererFile).href);
  }

  signal(win: BrowserWindow, signal: WindowSignal) {
    if (!win.isDestroyed()) win.webContents.send('window-signal', signal);
  }

  broadcast(channel: string, payload: unknown) {
    for (const win of [this.main, this.capture, this.search]) {
      if (win && !win.isDestroyed()) win.webContents.send(channel, payload);
    }
  }

  /** 마우스가 있는 화면의 위쪽 가운데에 둔다. */
  private place(win: BrowserWindow, topRatio: number) {
    const { workArea } = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
    const [w, h] = win.getSize();
    const width = Math.min(w, workArea.width - 40);
    const height = Math.min(h, workArea.height - 40);
    win.setBounds({
      x: Math.round(workArea.x + (workArea.width - width) / 2),
      y: Math.round(workArea.y + Math.max(20, (workArea.height - height) * topRatio)),
      width,
      height,
    });
  }

  private present(win: BrowserWindow) {
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
    win.webContents.focus();
  }

  /** 새 메모. 숨겨져 있었으면 빈 입력창으로, 이미 떠 있으면 쓰던 내용 그대로 앞으로 가져온다. */
  openCapture(draftId?: string | null) {
    const fresh = !this.capture.isVisible();
    if (fresh) this.place(this.capture, 0.25);
    this.signal(this.capture, { type: 'capture-open', draftId: draftId ?? null, fresh });
    this.present(this.capture);
  }

  openSearch() {
    if (!this.search.isVisible()) this.place(this.search, 0.2);
    this.signal(this.search, { type: 'search-open' });
    this.present(this.search);
  }

  showMain(opts: Omit<Extract<WindowSignal, { type: 'main-open' }>, 'type'>) {
    this.signal(this.main, { type: 'main-open', ...opts });
    this.present(this.main);
  }

  hide(win: BrowserWindow) {
    if (win === this.main) win.hide();
    else if (win.isVisible()) {
      // 숨기면 Windows 가 바로 아래 창(원래 쓰던 앱)에 포커스를 돌려준다.
      win.blur();
      win.hide();
    }
  }
}
