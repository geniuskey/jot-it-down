import { describe, expect, it } from 'vitest';
import { drain, enableAi, FakeOllama, makeCore } from './helpers.ts';

function setup(embed = true) {
  const fake = new FakeOllama();
  const core = makeCore({ fetch: fake.fetch });
  return { fake, core, ready: enableAi(core, fake, embed) };
}

describe('AI 관련 메모와 자동 정리', () => {
  it('AI가 꺼져 있으면 아무 데이터도 보내지 않는다', async () => {
    const fake = new FakeOllama();
    const core = makeCore({ fetch: fake.fetch });
    await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    expect(await core.worker.runOnce()).toBe('disabled');
    expect(fake.calls).toEqual([]);
    expect((await core.call('memo.list', {})).items[0].ai).toBe('off');
  });

  it('관련 메모를 이유와 함께 추천하고, 제목·태그를 붙이되 원문은 바꾸지 않는다', async () => {
    const { core, fake, ready } = setup();
    await ready;
    const a = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    await drain(core);
    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    expect((await core.call('memo.get', { id: b.id }))!.memo.ai).toBe('pending');
    await drain(core);

    const detail = (await core.call('memo.get', { id: b.id }))!;
    expect(detail.memo.body).toBe('좌석 맞교환에 임시 빈자리를 사용');
    expect(detail.memo.ai).toBe('done');
    expect(detail.memo.title).toBe('좌석 맞교환에 임시 빈자리를 사용'.slice(0, 20));
    expect(detail.memo.titleSource).toBe('ai');
    expect(detail.memo.tags.map((t) => [t.name, t.source])).toEqual([['좌석배치', 'ai']]);
    expect(detail.related).toEqual([
      expect.objectContaining({ id: a.id, reason: '둘 다 빈자리를 써서 자리를 옮기는 방법' }),
    ]);
    // 예전 메모에서도 새 메모로 거슬러 갈 수 있다.
    expect((await core.call('memo.get', { id: a.id }))!.related.map((r) => r.id)).toEqual([b.id]);
    expect((await core.call('memo.get', { id: a.id }))!.memo.body).toBe('빈자리부터 이동 시작');
    // 데이터는 설정한 Ollama 로만 갔다.
    expect(fake.calls.every((u) => u.startsWith('http://studio.test:11434/'))).toBe(true);
  });

  it('근거가 없으면 추천 없이 둔다', async () => {
    const { core, ready } = setup();
    await ready;
    await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    const m = await core.call('memo.create', { body: '반도체열화상카메라 견적' });
    await drain(core);
    const d = (await core.call('memo.get', { id: m.id }))!;
    expect(d.related).toEqual([]);
    expect(d.memo.ai).toBe('done');
  });

  it('기존 태그를 다시 쓰고, 다시 시도해도 메모·태그·추천이 중복되지 않는다', async () => {
    const { core, ready } = setup();
    await ready;
    const a = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    await core.call('memo.addTag', { id: a.id, name: '좌석 배치' });
    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    await drain(core);
    for (let i = 0; i < 3; i++) {
      await core.call('ai.retry', { id: b.id });
      await drain(core);
    }
    const tags = await core.call('tag.list', {});
    expect(tags).toEqual([expect.objectContaining({ name: '좌석 배치', count: 2 })]);
    expect((await core.call('memo.list', {})).total).toBe(2);
    expect((await core.call('memo.get', { id: b.id }))!.related).toHaveLength(1);
    expect((await core.call('memo.get', { id: b.id }))!.memo.tags).toHaveLength(1);
  });

  it('편집 전 내용으로 만든 결과는 버리고, 최신 내용으로 다시 분석한다', async () => {
    const { core, fake, ready } = setup();
    await ready;
    const m = await core.call('memo.create', { body: '처음 내용' });
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const seen: string[] = [];
    fake.chatHandler = async (req) => {
      seen.push(req.newMemo);
      if (seen.length === 1) await gate;
      return { title: `제목:${req.newMemo}`, tags: [], judgments: [] };
    };
    const running = core.worker.runOnce();
    await new Promise((r) => setTimeout(r, 20));
    await core.call('memo.update', { id: m.id, body: '고친 내용' });
    release();
    expect(await running).toBe('stale');
    expect((await core.call('memo.get', { id: m.id }))!.memo.title).toBeNull();

    await drain(core);
    const d = (await core.call('memo.get', { id: m.id }))!;
    expect(seen).toEqual(['처음 내용', '고친 내용']);
    expect(d.memo.title).toBe('제목:고친 내용');
    expect(d.memo.body).toBe('고친 내용');
  });

  it('분석 중에 삭제한 메모는 다시 나타나지 않는다', async () => {
    const { core, fake, ready } = setup();
    await ready;
    const a = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    await drain(core);
    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const base = fake.chatHandler;
    fake.chatHandler = async (req) => {
      await gate;
      return base(req);
    };
    const running = core.worker.runOnce();
    await new Promise((r) => setTimeout(r, 20));
    await core.call('memo.delete', { id: b.id });
    release();
    expect(await running).toBe('stale');
    expect(await core.call('memo.get', { id: b.id })).toBeNull();
    expect((await core.call('memo.get', { id: a.id }))!.related).toEqual([]);
    expect((await core.call('memo.list', {})).items.map((x) => x.id)).toEqual([a.id]);
    expect(await core.call('search', { query: '맞교환' })).toEqual([]);

    // 관련 메모로 걸린 쪽을 지워도 추천에서 빠진다.
    fake.chatHandler = base;
    await core.call('memo.restore', { id: b.id });
    await drain(core);
    expect((await core.call('memo.get', { id: b.id }))!.related.map((r) => r.id)).toEqual([a.id]);
    await core.call('memo.delete', { id: a.id });
    expect((await core.call('memo.get', { id: b.id }))!.related).toEqual([]);
    expect((await core.call('memo.get', { id: b.id }))!.memo.relatedCount).toBe(0);
  });

  it('사용자가 고친 제목, 뗀 태그, 숨긴 추천은 다시 분석해도 되살아나지 않는다', async () => {
    const { core, ready } = setup();
    await ready;
    const a = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    await drain(core);
    let d = (await core.call('memo.get', { id: b.id }))!;
    expect(d.related.map((r) => r.id)).toEqual([a.id]);

    await core.call('memo.setTitle', { id: b.id, title: '내가 붙인 제목' });
    await core.call('memo.removeTag', { id: b.id, tagId: d.memo.tags[0].id });
    await core.call('memo.addTag', { id: b.id, name: '내 태그' });
    await core.call('memo.hideRelated', { id: b.id, relatedId: a.id });

    await core.call('ai.reanalyzeAll', {});
    await drain(core);
    d = (await core.call('memo.get', { id: b.id }))!;
    expect(d.memo.title).toBe('내가 붙인 제목');
    expect(d.memo.tags.map((t) => [t.name, t.source])).toEqual([['내 태그', 'user']]);
    expect(d.related).toEqual([]);
    expect((await core.call('memo.get', { id: a.id }))!.related).toEqual([]);

    // 비운 제목도 그대로 비어 있다.
    await core.call('memo.setTitle', { id: b.id, title: null });
    await core.call('ai.retry', { id: b.id });
    await drain(core);
    expect((await core.call('memo.get', { id: b.id }))!.memo.title).toBeNull();
  });

  it('Ollama가 꺼져 있어도 쓰기·편집·검색이 되고, 복구 뒤 다시 시도하면 중복 없이 처리된다', async () => {
    const { core, fake, ready } = setup();
    await ready;
    fake.offline = true;
    const a = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    expect(await core.worker.runOnce()).toBe('offline');
    let st = await core.call('ai.status', {});
    expect(st.state).toBe('offline');
    expect(st.pending).toBe(1);
    expect(st.failed).toBe(0);
    expect(st.lastError).toMatch(/연결할 수 없습니다/);
    expect(st.nextRetryAt).not.toBeNull();

    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    await core.call('memo.update', { id: a.id, body: '빈자리부터 이동 시작 (확인)' });
    expect((await core.call('search', { query: '맞교환' })).map((h) => h.id)).toEqual([b.id]);
    expect(await core.worker.runOnce()).toBe('offline');

    fake.offline = false;
    await core.call('ai.retry', {});
    await drain(core);
    st = await core.call('ai.status', {});
    expect(st).toMatchObject({ state: 'idle', pending: 0, failed: 0, lastError: null });
    const d = (await core.call('memo.get', { id: b.id }))!;
    expect(d.memo.body).toBe('좌석 맞교환에 임시 빈자리를 사용');
    expect(d.related.map((r) => r.id)).toEqual([a.id]);
    expect((await core.call('memo.list', {})).total).toBe(2);
    expect(await core.call('tag.list', {})).toHaveLength(1);
  });

  it('모델 응답이 계속 잘못되면 실패로 표시하고, 다시 시도할 수 있다', async () => {
    const clock = { t: 1_000_000 };
    const fake = new FakeOllama();
    const core = makeCore({ fetch: fake.fetch, now: () => clock.t });
    await enableAi(core, fake);
    fake.chatHandler = () => '이건 JSON 이 아님';
    const m = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    for (let i = 0; i < 3; i++) {
      expect(await core.worker.runOnce()).toBe('processed');
      clock.t += 120_000;
    }
    expect(await core.worker.runOnce()).toBe('idle');
    let d = (await core.call('memo.get', { id: m.id }))!;
    expect(d.memo.ai).toBe('failed');
    expect(d.aiError).toMatch(/JSON/);
    expect((await core.call('ai.status', {})).failed).toBe(1);

    fake.chatHandler = () => ({ title: '좌석 이동 순서', tags: ['좌석배치'], judgments: [] });
    await core.call('ai.retry', {});
    await drain(core);
    d = (await core.call('memo.get', { id: m.id }))!;
    expect(d.memo).toMatchObject({ ai: 'done', title: '좌석 이동 순서' });
    expect(d.aiError).toBeNull();
  });

  it('임베딩이 실패해도 글자 겹침 후보로 추천한다', async () => {
    const { core, fake, ready } = setup();
    await ready;
    fake.embedFails = true;
    const a = await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    await drain(core);
    expect((await core.call('memo.get', { id: b.id }))!.related.map((r) => r.id)).toEqual([a.id]);
  });

  it('모델이 후보에 없는 번호를 대면 무시한다', async () => {
    const { core, fake, ready } = setup();
    await ready;
    await core.call('memo.create', { body: '빈자리부터 이동 시작' });
    const b = await core.call('memo.create', { body: '좌석 맞교환에 임시 빈자리를 사용' });
    fake.chatHandler = () => ({
      title: 't',
      tags: [],
      judgments: [
        { ref: 99, shared: '없는 후보', verdict: '관련' },
        { ref: 1, shared: '', verdict: '관련' },
        { ref: 1, shared: '빈자리', verdict: '무관' },
      ],
    });
    await drain(core);
    expect((await core.call('memo.get', { id: b.id }))!.related).toEqual([]);
  });
});
