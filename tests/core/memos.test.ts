import { describe, expect, it } from 'vitest';
import { Clock, makeCore, tempDir, trackClose } from './helpers.ts';

describe('입력과 저장', () => {
  it('공백·줄바꿈뿐인 입력은 저장하지 않는다', async () => {
    const core = makeCore();
    for (const body of ['', '   ', '\n\n\t', '　 \n', '​\n']) {
      await expect(core.call('memo.create', { body })).rejects.toMatchObject({ code: 'EMPTY' });
    }
    expect((await core.call('memo.list', {})).total).toBe(0);
  });

  it('여러 문단을 그대로 저장하고 생성·수정 시각을 남긴다', async () => {
    const clock = new Clock();
    const core = makeCore({ now: clock.now });
    const body = '첫 문단 첫 줄\r\n둘째 줄\r\n\r\n  들여쓴 둘째 문단\n';
    const m = await core.call('memo.create', { body });
    expect(m.body).toBe('첫 문단 첫 줄\n둘째 줄\n\n  들여쓴 둘째 문단');
    expect(m.createdAt).toBe(clock.t);
    expect(m.updatedAt).toBe(clock.t);

    clock.tick(60_000);
    const same = await core.call('memo.update', { id: m.id, body: m.body });
    expect(same.revision).toBe(1);
    expect(same.updatedAt).toBe(m.createdAt);

    const edited = await core.call('memo.update', { id: m.id, body: `${m.body}\n추가` });
    expect(edited.revision).toBe(2);
    expect(edited.createdAt).toBe(m.createdAt);
    expect(edited.updatedAt).toBe(clock.t);
    await expect(core.call('memo.update', { id: m.id, body: '  ' })).rejects.toMatchObject({ code: 'EMPTY' });
  });

  it('저장 직후 최근 목록에 나타나고, 삭제는 되돌릴 수 있다', async () => {
    const core = makeCore();
    const a = await core.call('memo.create', { body: '하나' });
    const b = await core.call('memo.create', { body: '둘' });
    const list = await core.call('memo.list', {});
    expect(list.items.map((m) => m.id)).toEqual([b.id, a.id]);
    await core.call('memo.delete', { id: a.id });
    expect((await core.call('memo.list', {})).items.map((m) => m.id)).toEqual([b.id]);
    expect(await core.call('memo.get', { id: a.id })).toBeNull();
    await core.call('memo.restore', { id: a.id });
    expect((await core.call('memo.list', {})).total).toBe(2);
  });

  it('초안: 저장·목록·복구, 빈 내용이면 지우고, 메모로 저장하면 사라진다', async () => {
    const core = makeCore();
    expect(await core.call('draft.save', { id: 'd1', body: '쓰다 만 생각' })).toMatchObject({ id: 'd1', body: '쓰다 만 생각' });
    await core.call('draft.save', { id: 'd1', body: '쓰다 만 생각 더' });
    await core.call('draft.save', { id: 'd2', body: '   ' });
    expect((await core.call('draft.list', {})).map((d) => d.id)).toEqual(['d1']);
    expect((await core.call('draft.get', { id: 'd1' }))?.body).toBe('쓰다 만 생각 더');

    await core.call('draft.save', { id: 'd1', body: '' });
    expect(await core.call('draft.list', {})).toEqual([]);

    await core.call('draft.save', { id: 'd3', body: '완성할 초안' });
    await core.call('memo.create', { body: '완성할 초안 끝', draftId: 'd3' });
    expect(await core.call('draft.list', {})).toEqual([]);
    await expect(core.call('draft.save', { id: '../x', body: 'a' })).rejects.toMatchObject({ code: 'INVALID' });
  });

  it('다시 열어도 메모·초안이 남아 있고, 지운 메모는 완전히 정리된다', async () => {
    const dataDir = tempDir();
    const first = makeCore({ dataDir });
    const keep = await first.call('memo.create', { body: '재시작 뒤에도 남는 한글 메모\n둘째 줄' });
    const gone = await first.call('memo.create', { body: '지울 메모' });
    await first.call('memo.delete', { id: gone.id });
    await first.call('draft.save', { id: 'draft-1', body: '창을 닫았던 초안' });
    trackClose(first);
    await first.close();

    const second = makeCore({ dataDir });
    expect((await second.call('memo.get', { id: keep.id }))?.memo.body).toBe('재시작 뒤에도 남는 한글 메모\n둘째 줄');
    expect(await second.call('memo.get', { id: gone.id })).toBeNull();
    await expect(second.call('memo.restore', { id: gone.id })).rejects.toMatchObject({ code: 'NOT_FOUND' });
    expect((await second.call('draft.list', {})).map((d) => d.body)).toEqual(['창을 닫았던 초안']);
    expect((await second.call('search', { query: '한글 메모' })).map((h) => h.id)).toEqual([keep.id]);
  });
});

describe('태그와 제목', () => {
  it('태그를 붙이고 떼고, 태그별로 모아 본다', async () => {
    const core = makeCore();
    const a = await core.call('memo.create', { body: '좌석 이야기' });
    const b = await core.call('memo.create', { body: '장비 이야기' });
    await core.call('memo.addTag', { id: a.id, name: '#좌석 배치' });
    const m = await core.call('memo.addTag', { id: b.id, name: '좌석배치' });
    expect(m.tags.map((t) => t.name)).toEqual(['좌석 배치']);
    const tags = await core.call('tag.list', {});
    expect(tags).toEqual([{ id: m.tags[0].id, name: '좌석 배치', count: 2 }]);
    const filtered = await core.call('memo.list', { tagId: m.tags[0].id });
    expect(filtered.items.map((x) => x.id).sort()).toEqual([a.id, b.id].sort());

    await core.call('memo.removeTag', { id: a.id, tagId: m.tags[0].id });
    expect((await core.call('tag.list', {}))[0].count).toBe(1);
    expect((await core.call('search', { query: '이야기', tagId: m.tags[0].id })).map((h) => h.id)).toEqual([b.id]);
  });

  it('사용자가 정한 제목을 저장한다', async () => {
    const core = makeCore();
    const m = await core.call('memo.create', { body: '본문' });
    const t = await core.call('memo.setTitle', { id: m.id, title: '  내 제목\n ' });
    expect(t).toMatchObject({ title: '내 제목', titleSource: 'user' });
    const cleared = await core.call('memo.setTitle', { id: m.id, title: '' });
    expect(cleared).toMatchObject({ title: null, titleSource: 'user' });
  });
});

describe('설정', () => {
  it('Ollama 주소를 정리하고, 잘못된 단축키를 거른다', async () => {
    const core = makeCore();
    const s = await core.call('settings.update', { ai: { baseUrl: 'mac-studio.local:11434/' } });
    expect(s.ai.baseUrl).toBe('http://mac-studio.local:11434');
    await expect(core.call('settings.update', { shortcuts: { capture: 'N' } })).rejects.toMatchObject({ code: 'INVALID' });
    await expect(
      core.call('settings.update', { shortcuts: { capture: 'Control+Alt+F', search: 'Control+Alt+F' } }),
    ).rejects.toMatchObject({ code: 'INVALID' });
    expect((await core.call('settings.update', { shortcuts: { capture: 'Control+Shift+M' } })).shortcuts.capture).toBe(
      'Control+Shift+M',
    );
  });
});
