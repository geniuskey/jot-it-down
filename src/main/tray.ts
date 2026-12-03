import { Menu, nativeImage, Tray } from 'electron';
import trayWin from '../../resources/tray.png?asset';
import trayMac from '../../resources/trayTemplate.png?asset';
import type { Settings } from '../shared/types.ts';

let tray: Tray | null = null;

export function formatAccelerator(acc: string): string {
  return acc
    .split('+')
    .map((k) => (k === 'Control' || k === 'CommandOrControl' || k === 'CmdOrCtrl' ? 'Ctrl' : k === 'Super' ? 'Win' : k))
    .join('+');
}

export function createTray(actions: { openCapture: () => void; openSearch: () => void; showMain: () => void; quit: () => void }) {
  const image = nativeImage.createFromPath(process.platform === 'darwin' ? trayMac : trayWin);
  if (process.platform === 'darwin') image.setTemplateImage(true);
  tray = new Tray(image);
  tray.setContextMenu(
    Menu.buildFromTemplate([
      { label: '새 메모', click: actions.openCapture },
      { label: '검색', click: actions.openSearch },
      { label: '메모 목록 열기', click: actions.showMain },
      { type: 'separator' },
      { label: '일단적어 종료', click: actions.quit },
    ]),
  );
  // Windows: 아이콘을 누르면 메모 목록을 연다(오른쪽 단추는 메뉴).
  tray.on('click', actions.showMain);
  return tray;
}

export function updateTrayTooltip(shortcuts: Settings['shortcuts']) {
  tray?.setToolTip(
    `일단적어 — 새 메모 ${formatAccelerator(shortcuts.capture)} · 검색 ${formatAccelerator(shortcuts.search)}`,
  );
}
