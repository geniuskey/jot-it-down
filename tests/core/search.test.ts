import { describe, expect, it } from 'vitest';
import type { SearchHit } from '../../src/shared/types.ts';
import { makeCore } from './helpers.ts';

const highlighted = (hit: SearchHit) => hit.segments.filter((s) => s.h).map((s) => s.t);

describe('전체 본문 부분 검색', () => {
  it('한글 단어 중간 일치를 찾고 강조한다 (반도체열화상카메라 → 화상카)', async () => {
    const core = makeCore();
    await core.call('memo.create', { body: '오늘 본 반도체열화상카메라 견적 받기' });
    await core.call('memo.create', { body: '전혀 다른 메모' });
    const hits = await core.call('search', { query: '화상카' });
    expect(hits).toHaveLength(1);
    expect(highlighted(hits[0])).toEqual(['화상카']);
    expect(hits[0].segments.map((s) => s.t).join('')).toContain('반도체열화상카메라');
  });

  it('영문 대소문자를 구분하지 않고, 원문 표기 그대로 강조한다', async () => {
    const core = makeCore();
    await core.call('memo.create', { body: 'FLIR Thermal Camera 렌탈' });
    const hits = await core.call('search', { query: 'thermal CAM' });
    expect(hits).toHaveLength(1);
    expect(highlighted(hits[0])).toEqual(['Thermal', 'Cam']);
  });

  it('숫자와 기호를 글자 그대로 찾는다', async () => {
    const core = makeCore();
    const target = await core.call('memo.create', { body: 'C++ 빌드 50% 완료 (v2.1) a_b "인용" #해시 x*y 3.14' });
    await core.call('memo.create', { body: 'C 빌드 500 완료 v21 ab 인용 해시 xy 314' });
    for (const q of ['C++', '50%', '(v2.1)', 'a_b', '"인용"', '#해시', 'x*y', '3.14', '%', '_', '*']) {
      const hits = await core.call('search', { query: q });
      expect(hits.map((h) => h.id), `검색어 ${q}`).toEqual([target.id]);
    }
  });

  it('한두 글자 검색어도 찾는다', async () => {
    const core = makeCore();
    const m = await core.call('memo.create', { body: '반도체열화상카메라' });
    expect((await core.call('search', { query: '화' })).map((h) => h.id)).toEqual([m.id]);
    expect((await core.call('search', { query: '카메' })).map((h) => h.id)).toEqual([m.id]);
    expect(await core.call('search', { query: '없' })).toEqual([]);
  });

  it('여러 조각은 모두 들어 있어야 한다', async () => {
    const core = makeCore();
    const m = await core.call('memo.create', { body: '반도체 공정용 열화상카메라' });
    expect((await core.call('search', { query: '반도체 카메라' })).map((h) => h.id)).toEqual([m.id]);
    expect(await core.call('search', { query: '반도체 비행기' })).toEqual([]);
  });

  it('수정하면 새 내용으로 검색되고, 삭제하면 결과에서 빠진다', async () => {
    const core = makeCore();
    const m = await core.call('memo.create', { body: '처음 적은 문장' });
    await core.call('memo.update', { id: m.id, body: '고쳐 쓴 열화상카메라 문장' });
    expect(await core.call('search', { query: '처음 적은' })).toEqual([]);
    expect((await core.call('search', { query: '화상카' })).map((h) => h.id)).toEqual([m.id]);

    await core.call('memo.delete', { id: m.id });
    expect(await core.call('search', { query: '화상카' })).toEqual([]);
    expect(await core.call('search', { query: '고' })).toEqual([]);

    await core.call('memo.restore', { id: m.id });
    expect((await core.call('search', { query: '화상카' })).map((h) => h.id)).toEqual([m.id]);
  });

  it('긴 본문은 일치 위치 주변 문장만 보여 준다', async () => {
    const core = makeCore();
    const filler = '가나다라마바사 '.repeat(40);
    await core.call('memo.create', { body: `${filler}\n여기서 반도체열화상카메라 이야기\n${filler}` });
    const [hit] = await core.call('search', { query: '화상카' });
    const text = hit.segments.map((s) => s.t).join('');
    expect(text.startsWith('…')).toBe(true);
    expect(text).toContain('여기서 반도체열화상카메라');
    expect(text.length).toBeLessThan(220);
  });

  it('최근 수정한 메모가 먼저 나온다', async () => {
    let t = 1_000_000;
    const core = makeCore({ now: () => (t += 1000) });
    const a = await core.call('memo.create', { body: '공통 단어 하나' });
    const b = await core.call('memo.create', { body: '공통 단어 둘' });
    expect((await core.call('search', { query: '공통' })).map((h) => h.id)).toEqual([b.id, a.id]);
    await core.call('memo.update', { id: a.id, body: '공통 단어 하나 (고침)' });
    expect((await core.call('search', { query: '공통' })).map((h) => h.id)).toEqual([a.id, b.id]);
  });
});
