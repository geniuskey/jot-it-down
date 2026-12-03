import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test } from '@playwright/test';
import { core, jot, launch, newDataDir, visible, type Launched } from './app.ts';

const shots = 'test-results/screens';

test.describe.configure({ mode: 'serial' });

let L: Launched;
const dataDir = newDataDir();

test.beforeAll(async () => {
  L = await launch(dataDir);
});

test.afterAll(async () => {
  await L?.app.close();
});

test('전역 단축키 동작으로 빈 입력창이 열리고 커서가 본문에 있다', async () => {
  await jot(L.app, 'openCapture');
  await expect.poll(() => visible(L.app, 'capture')).toBe(true);
  const input = L.capture.getByTestId('capture-input');
  await expect(input).toBeFocused();
  await expect(input).toHaveValue('');
  await L.capture.screenshot({ path: `${shots}/capture-empty.png` });
});

test('공백뿐인 입력은 저장하지 않는다', async () => {
  const input = L.capture.getByTestId('capture-input');
  await input.fill('   \n\n  ');
  await L.capture.keyboard.press('Control+Enter');
  await expect(L.capture.getByText('빈 메모는 저장하지 않아요.')).toBeVisible();
  expect(await visible(L.app, 'capture')).toBe(true);
  expect((await core<{ total: number }>(L.app, 'memo.list')).total).toBe(0);
  await input.fill('');
});

test('한글 조합 중 Enter 는 저장하지 않고, 조합이 끝난 뒤 저장한다', async () => {
  const input = L.capture.getByTestId('capture-input');
  await input.fill('반도체열화상카메라 견적 다시 받기');
  // 조합 중: 일반 Enter·Ctrl+Enter 모두 저장하지 않는다.
  await input.evaluate((el) => {
    el.dispatchEvent(new CompositionEvent('compositionstart', { data: '' }));
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true }));
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, isComposing: true, bubbles: true }));
  });
  await L.capture.waitForTimeout(300);
  expect((await core<{ total: number }>(L.app, 'memo.list')).total).toBe(0);
  expect(await visible(L.app, 'capture')).toBe(true);
  // 조합이 끝나면 미뤄 둔 저장을 한다(마지막 글자까지 포함).
  await input.evaluate((el: HTMLTextAreaElement) => {
    el.value += '\n둘째 줄 끝';
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new CompositionEvent('compositionend', { data: '끝' }));
  });
  await expect(L.capture.getByText('저장됨', { exact: false }).first()).toBeVisible();
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);
  const list = await core<{ items: { body?: string; preview: string }[] }>(L.app, 'memo.list');
  expect(list.items[0].preview).toBe('반도체열화상카메라 견적 다시 받기 둘째 줄 끝');
});

test('Ctrl+Enter 로 저장하고 닫으면 목록과 검색에 바로 나타난다', async () => {
  await jot(L.app, 'openCapture');
  const input = L.capture.getByTestId('capture-input');
  await expect(input).toHaveValue('');
  await L.capture.keyboard.insertText('빈자리부터 이동 시작');
  await L.capture.keyboard.press('Control+Enter');
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);
  await expect(L.main.getByTestId('memo-list')).toContainText('빈자리부터 이동 시작');
});

test('입력 중 닫아도 초안으로 남고, 다음 새 메모는 빈 화면이며, 초안을 이어 쓸 수 있다', async () => {
  await jot(L.app, 'openCapture');
  await L.capture.keyboard.insertText('쓰다 만 생각: 좌석 맞교환');
  await L.capture.keyboard.press('Escape');
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);
  await expect.poll(async () => (await core<unknown[]>(L.app, 'draft.list')).length).toBe(1);

  // 창 닫기(Alt+F4 와 같은 경로)도 초안을 남긴다.
  await jot(L.app, 'openCapture');
  await expect(L.capture.getByTestId('capture-input')).toHaveValue('');
  await L.capture.keyboard.insertText('창 닫기로 끝낸 초안');
  await L.app.evaluate(({ BrowserWindow }) => {
    BrowserWindow.getAllWindows()
      .find((w) => w.webContents.getURL().includes('view=capture'))!
      .close();
  });
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);
  await expect.poll(async () => (await core<unknown[]>(L.app, 'draft.list')).length).toBe(2);

  await jot(L.app, 'openCapture');
  const input = L.capture.getByTestId('capture-input');
  await expect(input).toHaveValue('');
  await L.capture.getByRole('button', { name: /초안 2/ }).click();
  await L.capture.screenshot({ path: `${shots}/capture-drafts.png` });
  await L.capture.getByRole('button', { name: /쓰다 만 생각/ }).click();
  await expect(input).toHaveValue('쓰다 만 생각: 좌석 맞교환');
  await input.press('End');
  await L.capture.keyboard.insertText('에 임시 빈자리를 사용');
  await L.capture.keyboard.press('Control+Enter');
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);
  await expect.poll(async () => (await core<unknown[]>(L.app, 'draft.list')).length).toBe(1);
  const list = await core<{ items: { preview: string }[] }>(L.app, 'memo.list');
  expect(list.items[0].preview).toBe('쓰다 만 생각: 좌석 맞교환에 임시 빈자리를 사용');
});

test('검색창에서 화상카로 찾고 강조하며, Enter 로 연다', async () => {
  await jot(L.app, 'openSearch');
  await expect.poll(() => visible(L.app, 'search')).toBe(true);
  const box = L.search.getByTestId('search-input');
  await expect(box).toBeFocused();
  await L.search.keyboard.insertText('화상카');
  const hit = L.search.getByTestId('search-hit');
  await expect(hit).toHaveCount(1);
  await expect(hit.locator('mark')).toHaveText('화상카');
  await expect(hit).toContainText('반도체열화상카메라');
  await L.search.screenshot({ path: `${shots}/search.png` });
  await L.search.keyboard.press('Enter');
  await expect.poll(() => visible(L.app, 'search')).toBe(false);
  await expect.poll(() => visible(L.app, 'main')).toBe(true);
  await expect(L.main.getByTestId('editor-body')).toHaveValue(/반도체열화상카메라/);
  // 일치한 부분이 선택되어 있다.
  const sel = await L.main.getByTestId('editor-body').evaluate((el: HTMLTextAreaElement) =>
    el.value.slice(el.selectionStart, el.selectionEnd),
  );
  expect(sel).toBe('화상카');
});

test('메모를 고치면 새 내용으로 검색되고, 지우면 빠지며 되돌릴 수 있다', async () => {
  const body = L.main.getByTestId('editor-body');
  await body.fill('반도체 열화상 카메라 견적 (수정)');
  await expect(L.main.getByTestId('save-state')).toHaveText('저장됨', { timeout: 5000 });
  expect(await core<unknown[]>(L.app, 'search', { query: '화상카' })).toHaveLength(0);
  expect(await core<unknown[]>(L.app, 'search', { query: '(수정)' })).toHaveLength(1);
  await expect(L.main.locator('.meta')).toContainText('수정');

  await L.main.getByTestId('delete').click();
  await expect(L.main.getByText('메모를 삭제했어요.')).toBeVisible();
  expect(await core<unknown[]>(L.app, 'search', { query: '(수정)' })).toHaveLength(0);
  await L.main.getByRole('button', { name: '되돌리기' }).click();
  await expect.poll(async () => (await core<unknown[]>(L.app, 'search', { query: '(수정)' })).length).toBe(1);
  await L.main.screenshot({ path: `${shots}/main.png` });
});

test('Markdown 으로 적으면 목록을 이어 주고, 메모 화면에서 보기·할 일 체크·고치기를 한다', async () => {
  // 링크는 실제 브라우저 대신 기록만 한다.
  await L.app.evaluate(({ shell }) => {
    (globalThis as { __opened?: string[] }).__opened = [];
    shell.openExternal = async (url: string) => {
      (globalThis as unknown as { __opened: string[] }).__opened.push(url);
    };
  });

  await jot(L.app, 'openCapture');
  const input = L.capture.getByTestId('capture-input');
  await expect(input).toHaveValue('');
  const k = L.capture.keyboard;
  await k.insertText('# 장보기');
  await k.press('Enter');
  await k.insertText('- [ ] 우유');
  await k.press('Enter'); // 다음 줄에 "- [ ] " 를 이어 준다
  await k.insertText('달걀');
  await k.press('Enter');
  await k.press('Enter'); // 빈 항목: 표시를 지우고 목록을 끝낸다
  await k.press('Enter');
  await k.insertText('자세한 건 https://example.com/list 참고');
  const body = '# 장보기\n- [ ] 우유\n- [ ] 달걀\n\n자세한 건 https://example.com/list 참고';
  await expect(input).toHaveValue(body);
  await k.press('ControlOrMeta+z'); // 실행 취소도 평소처럼 된다
  await expect(input).not.toHaveValue(body);
  await k.press('ControlOrMeta+Shift+z');
  await expect(input).toHaveValue(body);
  await k.press('Control+Enter');
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);

  const id = (await core<{ items: { id: number; preview: string }[] }>(L.app, 'memo.list')).items[0].id;
  await jot(L.app, 'showMain', id);
  // 목록에는 Markdown 표시를 뺀 제목이 보인다.
  await expect(L.main.getByTestId('memo-list')).toContainText('장보기');
  await expect(L.main.getByTestId('memo-list')).not.toContainText('# 장보기');

  const view = L.main.getByTestId('editor-view');
  await expect(view.locator('h1')).toHaveText('장보기');
  await expect(view.locator('input.task-box')).toHaveCount(2);
  await L.main.screenshot({ path: `${shots}/main-markdown.png` });

  // 체크하면 원문의 [ ] 가 [x] 로 바뀌어 저장된다.
  await view.locator('input.task-box').first().click();
  await expect.poll(async () => (await core<{ memo: { body: string } }>(L.app, 'memo.get', { id })).memo.body).toContain(
    '- [x] 우유',
  );
  await expect(view.locator('input.task-box').first()).toBeChecked();

  // 링크는 기본 브라우저로 연다.
  await view.locator('a').click();
  await expect.poll(() => L.app.evaluate(() => (globalThis as unknown as { __opened: string[] }).__opened)).toEqual([
    'https://example.com/list',
  ]);
  await expect(view).toBeVisible();

  // 글을 누르면 그 자리에서 원문을 고치고, Esc 로 다시 보기로 돌아간다.
  await view.getByText('달걀').click();
  const editorBody = L.main.getByTestId('editor-body');
  await expect(editorBody).toBeFocused();
  const caretLine = await editorBody.evaluate((el: HTMLTextAreaElement) => el.value.slice(0, el.selectionStart).split('\n').length);
  expect(caretLine).toBe(3);
  await L.main.keyboard.press('End');
  await L.main.keyboard.press('Enter');
  await L.main.keyboard.insertText('빵');
  await expect(editorBody).toHaveValue(/- \[ \] 달걀\n- \[ \] 빵\n/);
  await L.main.keyboard.press('Escape');
  await expect(view.locator('input.task-box')).toHaveCount(3);
  await expect.poll(async () => (await core<{ memo: { body: string } }>(L.app, 'memo.get', { id })).memo.body).toContain(
    '- [ ] 빵',
  );
});

test('설정에서 단축키 상태를 확인하고 바꿀 수 있다', async () => {
  await L.main.getByTestId('open-settings').click();
  await expect(L.main.getByTestId('settings')).toBeVisible();
  const status = await jot<{ capture: { registered: boolean }; search: { registered: boolean } }>(L.app, 'shortcutStatus');
  expect(status.capture.registered).toBe(true);
  expect(status.search.registered).toBe(true);
  await L.main.getByRole('button', { name: '새 메모 단축키 바꾸기' }).click();
  await L.main.keyboard.press('Control+Alt+Shift+J');
  await expect.poll(async () => (await core<{ shortcuts: { capture: string } }>(L.app, 'settings.get')).shortcuts.capture).toBe(
    'Control+Alt+Shift+J',
  );
  await expect.poll(async () => (await jot<{ capture: { accelerator: string; registered: boolean } }>(L.app, 'shortcutStatus')).capture).toEqual(
    { accelerator: 'Control+Alt+Shift+J', registered: true },
  );
  await L.main.screenshot({ path: `${shots}/settings.png` });
  await L.main.keyboard.press('Escape');
});

test('앱을 다시 켜도 메모가 남아 있고, Markdown 으로 내보낼 수 있다', async () => {
  await L.app.close();
  L = await launch(dataDir);
  await expect(L.main.getByTestId('memo-list')).toContainText('빈자리부터 이동 시작');
  expect((await core<unknown[]>(L.app, 'draft.list')).length).toBe(1);
  const out = join(dataDir, 'export.md');
  await core(L.app, 'export.markdown', { mode: 'single', path: out });
  const md = readFileSync(out, 'utf8');
  expect(md).toContain('반도체 열화상 카메라 견적 (수정)');
  expect(md).toContain('쓰다 만 생각: 좌석 맞교환에 임시 빈자리를 사용');
  expect(md).toMatch(/- 작성: \d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d/);
});
