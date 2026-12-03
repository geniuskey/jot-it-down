// 아이콘 PNG 만들기: npx electron scripts/make-icons.mjs
import { app, BrowserWindow } from 'electron';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const out = join(import.meta.dirname, '..', 'resources');

const appSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <defs><linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#31427a"/><stop offset="1" stop-color="#1c2649"/></linearGradient></defs>
  <rect x="72" y="72" width="880" height="880" rx="200" fill="url(#bg)"/>
  <rect x="236" y="318" width="552" height="72" rx="36" fill="#eef1fb"/>
  <rect x="236" y="476" width="432" height="72" rx="36" fill="#eef1fb" opacity="0.72"/>
  <rect x="236" y="634" width="240" height="72" rx="36" fill="#eef1fb" opacity="0.48"/>
  <rect x="528" y="586" width="64" height="168" rx="32" fill="#ffd43b"/>
</svg>`;

const traySvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
  <rect x="1" y="1" width="30" height="30" rx="7" fill="#2a3a6e"/>
  <rect x="7" y="9" width="18" height="3.2" rx="1.6" fill="#eef1fb"/>
  <rect x="7" y="15.5" width="10" height="3.2" rx="1.6" fill="#eef1fb" opacity="0.7"/>
  <rect x="19.5" y="13.5" width="3.4" height="10" rx="1.7" fill="#ffd43b"/>
</svg>`;

const trayTemplateSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
  <rect x="5" y="8" width="20" height="3.4" rx="1.7" fill="#000"/>
  <rect x="5" y="15" width="11" height="3.4" rx="1.7" fill="#000"/>
  <rect x="19" y="12.5" width="3.6" height="12" rx="1.8" fill="#000"/>
</svg>`;

let win;
async function render(svg, size, file) {
  win ??= new BrowserWindow({ width: 1024, height: 1024, show: false, frame: false, transparent: true,
    useContentSize: true, webPreferences: { offscreen: true } });
  const html = `<html><body style="margin:0;background:transparent;overflow:hidden">
    <img src="data:image/svg+xml;base64,${Buffer.from(svg).toString('base64')}" width="${size}" height="${size}" style="display:block"></body></html>`;
  await win.loadURL(`data:text/html;base64,${Buffer.from(html).toString('base64')}`);
  await new Promise((r) => setTimeout(r, 300));
  // 크게 그린 뒤 줄여서 가장자리를 매끄럽게 한다.
  const img = await win.webContents.capturePage({ x: 0, y: 0, width: size, height: size });
  writeFileSync(join(out, file), img.resize({ width: size, height: size }).toPNG());
  console.log('wrote', file, img.getSize());
}

app.disableHardwareAcceleration();
app.whenReady().then(async () => {
  await render(appSvg, 1024, 'icon.png');
  await render(traySvg, 32, 'tray.png');
  await render(trayTemplateSvg, 32, 'trayTemplate.png');
  win.destroy();
  writeFileSync(join(out, 'icon.svg'), appSvg);
  app.quit();
});
