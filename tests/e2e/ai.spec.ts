// 실제 Ollama 로 앱 화면에서 AI 흐름을 확인한다: OLLAMA_E2E=1 npx playwright test tests/e2e/ai.spec.ts
import { expect, test } from '@playwright/test';
import { core, jot, launch, visible, type Launched } from './app.ts';

const enabled = process.env.OLLAMA_E2E === '1';
const baseUrl = process.env.OLLAMA_URL ?? 'http://localhost:11434';
const shots = 'test-results/screens';

test.describe.configure({ mode: 'serial' });
test.skip(!enabled, 'OLLAMA_E2E=1 일 때만');

let L: Launched;

test.beforeAll(async () => {
  L = await launch();
});

test.afterAll(async () => {
  await L?.app.close();
});

async function write(text: string) {
  await jot(L.app, 'openCapture');
  await expect(L.capture.getByTestId('capture-input')).toHaveValue('');
  await L.capture.keyboard.insertText(text);
  await L.capture.keyboard.press('Control+Enter');
  await expect.poll(() => visible(L.app, 'capture')).toBe(false);
}

async function aiState(id: number) {
  return (await core<{ memo: { ai: string } }>(L.app, 'memo.get', { id })).memo.ai;
}

test('설정에서 Ollama 를 연결한다', async () => {
  await L.main.getByTestId('open-settings').click();
  await L.main.getByTestId('ai-enabled').check();
  await L.main.getByTestId('ollama-url').fill(baseUrl);
  await L.main.getByRole('button', { name: '연결 확인' }).click();
  await expect(L.main.getByText(/연결됨 · Ollama/)).toBeVisible({ timeout: 15_000 });
  const s = await core<{ ai: { enabled: boolean; chatModel: string; embedModel: string } }>(L.app, 'settings.get');
  expect(s.ai.enabled).toBe(true);
  expect(s.ai.chatModel).not.toBe('');
  console.log('models:', s.ai.chatModel, '/', s.ai.embedModel);
  await L.main.screenshot({ path: `${shots}/settings-ai.png` });
  await L.main.keyboard.press('Escape');
});

test('빈자리 메모가 있을 때 좌석 맞교환 메모를 추가하면 이전 메모가 관련 항목으로 나타난다', async () => {
  await write('빈자리부터 이동 시작');
  const first = (await core<{ items: { id: number }[] }>(L.app, 'memo.list')).items[0].id;
  await expect.poll(() => aiState(first), { timeout: 120_000 }).toBe('done');

  await write('좌석 맞교환에 임시 빈자리를 사용');
  const second = (await core<{ items: { id: number }[] }>(L.app, 'memo.list')).items[0].id;
  await jot(L.app, 'showMain', second);
  const related = L.main.getByTestId('related-item');
  await expect(related).toHaveCount(1, { timeout: 120_000 });
  await expect(related).toContainText('빈자리부터 이동 시작');
  await expect(L.main.getByTestId('editor-body')).toHaveValue('좌석 맞교환에 임시 빈자리를 사용');
  await L.main.screenshot({ path: `${shots}/main-related.png` });

  // 추천 항목에서 원문을 바로 연다.
  await related.click();
  await expect(L.main.getByTestId('editor-body')).toHaveValue('빈자리부터 이동 시작');
});

test('Ollama 가 꺼져도 쓰기·검색이 되고, 복구 뒤 다시 시도하면 중복 없이 처리된다', async () => {
  await core(L.app, 'settings.update', { ai: { baseUrl: 'http://127.0.0.1:9' } });
  await write('다음 주 화요일 팀 점심 장소 정하기');
  await expect(L.main.getByTestId('ai-chip')).toContainText('연결 끊김', { timeout: 20_000 });
  expect(await core<unknown[]>(L.app, 'search', { query: '점심 장소' })).toHaveLength(1);
  const id = (await core<{ items: { id: number }[] }>(L.app, 'memo.list')).items[0].id;
  await jot(L.app, 'showMain', id);
  await expect(L.main.getByTestId('related')).toContainText('연결이 끊겨');
  await L.main.screenshot({ path: `${shots}/main-offline.png` });

  await core(L.app, 'settings.update', { ai: { baseUrl } });
  await L.main.getByTestId('open-settings').click();
  await L.main.getByRole('button', { name: '다시 시도' }).click();
  await expect.poll(() => aiState(id), { timeout: 120_000 }).toBe('done');
  await L.main.keyboard.press('Escape');
  const list = await core<{ total: number; items: { id: number }[] }>(L.app, 'memo.list');
  expect(list.total).toBe(3);
  const detail = await core<{ memo: { body: string } }>(L.app, 'memo.get', { id });
  expect(detail.memo.body).toBe('다음 주 화요일 팀 점심 장소 정하기');
  const tags = await core<{ name: string }[]>(L.app, 'tag.list');
  expect(new Set(tags.map((t) => t.name)).size).toBe(tags.length);
  await expect(L.main.getByTestId('ai-chip')).toContainText('AI 연결됨');
});
