import { expect, test } from '@playwright/test';
import { core, jot, launch, newDataDir, shot, stickyWindows, supported, waitPage, type Launched } from './app.ts';

test.describe.configure({ mode: 'serial' });
test.skip(!supported, 'Windows(WebView2)에서만 앱 창을 몰 수 있다');

type Sticky = { memoId: number; color: string; open: boolean; x: number | null; w: number | null };

let L: Launched;
const dataDir = newDataDir();

test.beforeAll(async () => {
  L = await launch(dataDir);
});

test.afterAll(async () => {
  await L?.app.close();
});

test('새 스티커에 적으면 메모가 생기고, 스티커 메모 목록에 색과 함께 보인다', async () => {
  await jot(L.app, 'newSticky');
  const page = await waitPage(L.app, (u) => u.includes('view=sticky') && !u.includes('memo='));
  const body = page.getByTestId('sticky-body');
  await expect(body).toBeVisible();
  await body.click();
  await page.keyboard.insertText('# 오늘 할 일\n- [ ] 장비 반납');
  await expect.poll(async () => (await core<Sticky[]>(L.app, 'sticky.list')).length, { timeout: 5000 }).toBe(1);
  const [s] = await core<Sticky[]>(L.app, 'sticky.list');
  expect(s).toMatchObject({ color: 'yellow', open: true });
  expect((await stickyWindows(L.app)).map((w) => w.memoId)).toEqual([s.memoId]);

  // 색 바꾸기
  await page.getByTestId('sticky-menu').click();
  await page.getByTestId('sticky-color-green').click();
  await expect.poll(async () => (await core<Sticky[]>(L.app, 'sticky.list'))[0].color).toBe('green');
  await page.keyboard.press('Escape');
  await shot(page, 'sticky-green');

  await L.main.getByTestId('nav-stickies').click();
  await expect(L.main.getByTestId('memo-list')).toContainText('오늘 할 일');
  await expect(L.main.locator('[data-testid="memo-list"] .note-dot[data-note="green"]')).toBeVisible();
});

test('닫아도 메모는 남고, 메모 화면에서 다시 띄우면 같은 색으로 뜬다', async () => {
  const [s] = await core<Sticky[]>(L.app, 'sticky.list');
  const page = await waitPage(L.app, (u) => u.includes('view=sticky'));
  await page.getByTestId('sticky-close').click();
  await expect.poll(() => stickyWindows(L.app)).toEqual([]);
  expect((await core<Sticky[]>(L.app, 'sticky.list'))[0]).toMatchObject({ open: false, color: 'green' });

  await jot(L.app, 'showMain', s.memoId);
  await L.main.getByTestId('open-sticky').click();
  const again = await waitPage(L.app, (u) => u.includes(`memo=${s.memoId}`));
  await expect(again.getByTestId('sticky-view')).toContainText('장비 반납');
  expect((await core<Sticky[]>(L.app, 'sticky.list'))[0]).toMatchObject({ open: true, color: 'green' });
});

test('보기에서 할 일을 체크하면 저장되고, 메모를 지우면 스티커 창도 닫힌다', async () => {
  const [s] = await core<Sticky[]>(L.app, 'sticky.list');
  const page = await waitPage(L.app, (u) => u.includes(`memo=${s.memoId}`));
  await page.locator('[data-testid="sticky-view"] .task-box').click();
  await expect
    .poll(async () => (await core<{ memo: { body: string } }>(L.app, 'memo.get', { id: s.memoId })).memo.body)
    .toContain('- [x] 장비 반납');

  await page.getByTestId('sticky-menu').click();
  await page.getByTestId('sticky-delete').click();
  await page.getByTestId('sticky-delete-confirm').click();
  await expect.poll(() => stickyWindows(L.app)).toEqual([]);
  expect(await core(L.app, 'memo.get', { id: s.memoId })).toBeNull();
});
