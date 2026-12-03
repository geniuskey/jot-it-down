// 실제 Ollama 로 인수 시나리오를 돌린다: OLLAMA_E2E=1 npm run test:ollama
// OLLAMA_URL, OLLAMA_CHAT, OLLAMA_EMBED 로 대상과 모델을 바꿀 수 있다.
import { describe, expect, it } from 'vitest';
import { drain, makeCore } from './helpers.ts';

const enabled = process.env.OLLAMA_E2E === '1';
const baseUrl = process.env.OLLAMA_URL ?? 'http://localhost:11434';
const chatModel = process.env.OLLAMA_CHAT ?? 'qwen3.5:4b-mlx';
const embedModel = process.env.OLLAMA_EMBED ?? 'qwen3-embedding:4b-q8_0';

describe.runIf(enabled)('실제 Ollama 인수 시나리오', () => {
  it(`[${chatModel}] 빈자리 메모를 관련 항목으로 찾고, 다른 주제는 잇지 않는다`, { timeout: 600_000 }, async () => {
    const core = makeCore({ log: (m) => console.log(m) });
    const test = await core.testOllama(baseUrl);
    expect(test.ok, test.error).toBe(true);
    console.log('models:', test.models.map((m) => `${m.name}${m.embedding ? ' (embedding)' : ''}`).join(', '));

    await core.call('settings.update', { ai: { enabled: true, baseUrl, chatModel, embedModel } });
    const topicOf = new Map<number, string>();
    const add = async (topic: string, body: string) => {
      const m = await core.call('memo.create', { body });
      topicOf.set(m.id, topic);
      return m;
    };
    const old = await add('seat', '빈자리부터 이동 시작');
    await add('dental', '토요일 오전 치과 예약, 보험증 챙기기');
    await add('report', '분기 보고서 3장 그래프 색상 통일');
    await add('thermal', '반도체열화상카메라 견적 다시 받기');
    await drain(core);
    await add('dental', '치과 스케일링 다음달로 미루기');
    await add('report', '보고서 차트 팔레트 정리');
    await add('thermal', '열화상 카메라로 웨이퍼 온도 분포 측정');
    await drain(core);
    const fresh = await add('seat', '좌석 맞교환에 임시 빈자리를 사용');
    const t0 = Date.now();
    await drain(core);
    console.log(`새 메모 분석 시간: ${Date.now() - t0}ms`);

    const d = (await core.call('memo.get', { id: fresh.id }))!;
    expect(d.memo.body).toBe('좌석 맞교환에 임시 빈자리를 사용');
    expect(d.memo.title).toBeTruthy();
    expect(d.related.map((r) => r.id)).toContain(old.id);
    expect(d.related.find((r) => r.id === old.id)!.reason.length).toBeGreaterThan(1);

    const cross: string[] = [];
    let sameTopicLinks = 0;
    for (const [id, topic] of topicOf) {
      const md = (await core.call('memo.get', { id }))!;
      console.log(`#${id} [${topic}] ${md.memo.title} ${md.memo.tags.map((t) => '#' + t.name).join(' ')}`);
      for (const r of md.related) {
        const same = topicOf.get(r.id) === topic;
        console.log(`    ${same ? '✓' : '✗'} → #${r.id}: ${r.reason}`);
        if (same) sameTopicLinks++;
        else cross.push(`${id}→${r.id} ${r.reason}`);
      }
    }
    console.log(`같은 주제 연결 ${sameTopicLinks / 2}/4 쌍, 다른 주제 연결 ${cross.length / 2}`);
    expect(cross).toEqual([]);

    // 끊긴 주소로 바꿔도 쓰기·검색은 되고, 되돌린 뒤 다시 시도하면 중복 없이 처리된다.
    await core.call('settings.update', { ai: { baseUrl: 'http://127.0.0.1:9' } });
    const during = await core.call('memo.create', { body: '다음 주 화요일 팀 점심 장소 정하기' });
    expect(await core.worker.runOnce()).toBe('offline');
    expect((await core.call('search', { query: '점심 장' })).map((h) => h.id)).toEqual([during.id]);
    await core.call('settings.update', { ai: { baseUrl } });
    await core.call('ai.retry', {});
    await drain(core);
    expect((await core.call('ai.status', {})).failed).toBe(0);
    expect((await core.call('memo.list', {})).total).toBe(9);
    expect((await core.call('memo.get', { id: during.id }))!.memo.body).toBe('다음 주 화요일 팀 점심 장소 정하기');
    const tagNames = (await core.call('tag.list', {})).map((t) => t.name);
    expect(new Set(tagNames).size).toBe(tagNames.length);
    console.log('tags:', tagNames.join(', '));
  });
});
