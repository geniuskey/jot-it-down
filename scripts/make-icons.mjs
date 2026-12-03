// 아이콘 만들기: npm run icons
//   resources/*.svg  →  resources/icon.png(1024), tray.png·trayTemplate.png(32)
//   resources/icon.svg  →  src-tauri/icons/* (Windows .ico, macOS .icns, PNG 여러 크기)
// SVG 를 Playwright Chromium 으로 그린다(처음 한 번 `npx playwright install chromium`).
import { chromium } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const res = join(root, 'resources');

async function render(page, svgFile, size, outFile) {
  const svg = readFileSync(join(res, svgFile));
  const src = `data:image/svg+xml;base64,${svg.toString('base64')}`;
  await page.setViewportSize({ width: size, height: size });
  await page.setContent(
    `<html><body style="margin:0;background:transparent"><img src="${src}" width="${size}" height="${size}" style="display:block"></body></html>`,
  );
  await page.waitForFunction(() => document.images[0]?.complete);
  writeFileSync(join(res, outFile), await page.screenshot({ omitBackground: true }));
  console.log('wrote', outFile);
}

const browser = await chromium.launch();
const page = await browser.newPage({ deviceScaleFactor: 1 });
await render(page, 'icon.svg', 1024, 'icon.png');
await render(page, 'tray.svg', 32, 'tray.png');
await render(page, 'trayTemplate.svg', 32, 'trayTemplate.png');
await browser.close();

execFileSync('npx', ['tauri', 'icon', join(res, 'icon.png'), '-o', join(root, 'src-tauri', 'icons')], {
  stdio: 'inherit',
  shell: process.platform === 'win32',
});

// 데스크톱(Windows·macOS)에서 쓰지 않는 모바일·스토어용 파일은 지운다.
const icons = join(root, 'src-tauri', 'icons');
for (const name of readdirSync(icons)) {
  if (name === 'android' || name === 'ios' || /^(Square\d+x\d+Logo|StoreLogo)\.png$/.test(name)) {
    rmSync(join(icons, name), { recursive: true, force: true });
  }
}
