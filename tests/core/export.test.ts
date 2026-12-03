import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { renderSingle, safeFileName } from '../../src/core/export.ts';
import { isoLocal } from '../../src/core/text.ts';
import { Clock, makeCore, tempDir } from './helpers.ts';

describe('Markdown 내보내기', () => {
  it('파일 하나에 원문·줄바꿈·메모별 시각·태그를 담는다', async () => {
    const clock = new Clock();
    const core = makeCore({ now: clock.now });
    const a = await core.call('memo.create', { body: '첫째 메모\n둘째 줄\n\n셋째 문단' });
    clock.tick(3_600_000);
    await core.call('memo.update', { id: a.id, body: '첫째 메모\n둘째 줄\n\n셋째 문단 (고침)' });
    await core.call('memo.addTag', { id: a.id, name: '좌석 배치' });
    const b = await core.call('memo.create', { body: '# 마크다운 제목처럼 쓴 메모' });

    const out = join(tempDir(), '내보내기.md');
    const r = await core.call('export.markdown', { mode: 'single', path: out });
    expect(r).toEqual({ path: out, count: 2 });
    const md = readFileSync(out, 'utf8');
    expect(md).toContain('첫째 메모\n둘째 줄\n\n셋째 문단 (고침)');
    expect(md).toContain(`- 작성: ${isoLocal(a.createdAt)}`);
    expect(md).toContain(`- 수정: ${isoLocal(clock.t)}`);
    expect(md).toContain('- 태그: #좌석_배치');
    expect(md).toContain(`- 번호: ${b.id}`);
    expect(md).toMatch(/- 작성: \d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d/);
    expect(md.indexOf('첫째 메모')).toBeLessThan(md.indexOf('마크다운 제목처럼'));
  });

  it('메모별 파일로 front matter 와 함께 내보낸다', async () => {
    const core = makeCore();
    const a = await core.call('memo.create', { body: '좌석: "맞교환" / 빈자리?\n다음 줄' });
    await core.call('memo.addTag', { id: a.id, name: '좌석' });
    await core.call('memo.setTitle', { id: a.id, title: '좌석: "맞교환"' });
    const dir = join(tempDir(), 'out');
    expect((await core.call('export.markdown', { mode: 'folder', path: dir })).count).toBe(1);
    const files = readdirSync(dir);
    expect(files).toHaveLength(1);
    expect(files[0]).toMatch(/^\d{4}-\d\d-\d\d 0001 좌석 맞교환\.md$/);
    const text = readFileSync(join(dir, files[0]), 'utf8');
    expect(text).toContain('title: "좌석: \\"맞교환\\""');
    expect(text).toContain('tags: ["좌석"]');
    expect(text.endsWith('좌석: "맞교환" / 빈자리?\n다음 줄\n')).toBe(true);
  });

  it('Windows 에서 못 쓰는 파일 이름을 고친다', () => {
    expect(safeFileName('a<b>c:d"e/f\\g|h?i*j')).toBe('a b c d e f g h i j');
    expect(safeFileName('CON')).toBe('_CON');
    expect(safeFileName('끝에 점...')).toBe('끝에 점');
  });

  it('빈 목록도 내보낼 수 있다', () => {
    expect(renderSingle([], 0)).toContain('- 메모 수: 0');
  });
});
