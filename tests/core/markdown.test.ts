import { describe, expect, test } from 'vitest';
import { demoteHeadings, renderMemoFile, renderSingle } from '../../src/core/export.ts';
import { firstLine, preview } from '../../src/core/text.ts';
import { isExternalUrl, renderMarkdown, toggleTask } from '../../src/renderer/src/lib/markdown.ts';
import { listContinuation } from '../../src/renderer/src/lib/mdedit.ts';
import type { Memo } from '../../src/shared/types.ts';

/** 커서 자리(|)가 표시된 글로 Enter 를 눌렀을 때의 결과(|는 새 커서). */
function enter(marked: string): string | null {
  const at = marked.indexOf('|');
  const value = marked.replace('|', '');
  const edit = listContinuation(value, at, at);
  if (!edit) return null;
  const out = value.slice(0, edit.from) + edit.text + value.slice(edit.to);
  const caret = edit.from + edit.text.length;
  return out.slice(0, caret) + '|' + out.slice(caret);
}

describe('Markdown 보기', () => {
  test('제목·목록·강조·코드·인용을 그린다', () => {
    const html = renderMarkdown('# 회의록\n\n- **결정**: 금요일 배포\n- `npm run build`\n\n> 인용');
    expect(html).toContain('<h1 data-line="0">회의록</h1>');
    expect(html).toContain('<strong>결정</strong>');
    expect(html).toContain('<code>npm run build</code>');
    expect(html).toMatch(/<blockquote[^>]*>/);
  });

  test('Markdown 을 모르고 쓴 메모도 줄바꿈이 그대로 보인다', () => {
    expect(renderMarkdown('첫 줄\n둘째 줄')).toBe('<p data-line="0">첫 줄<br>\n둘째 줄</p>\n');
  });

  test('HTML 은 글자 그대로 보이고 실행되지 않는다', () => {
    const html = renderMarkdown('<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>');
    expect(html).not.toContain('<script');
    expect(html).not.toContain('<img');
    expect(html).toContain('&lt;script&gt;');
  });

  test('javascript: 링크는 만들지 않고, 주소는 http(s) 로 시작할 때만 링크가 된다', () => {
    expect(renderMarkdown('[누르기](javascript:alert(1))')).not.toContain('href="javascript');
    expect(renderMarkdown('readme.md 와 example.com 참고')).not.toContain('<a');
    expect(renderMarkdown('https://example.com/a?b=1 참고')).toContain('<a href="https://example.com/a?b=1">');
    expect(isExternalUrl('https://x.test')).toBe(true);
    expect(isExternalUrl('mailto:a@b.test')).toBe(true);
    expect(isExternalUrl('file:///C:/Windows')).toBe(false);
    expect(isExternalUrl('javascript:alert(1)')).toBe(false);
  });

  test('그림은 불러오지 않고 링크로 보여 준다', () => {
    const html = renderMarkdown('![도면](https://example.com/a.png)');
    expect(html).not.toContain('<img');
    expect(html).toContain('🖼 도면');
  });

  test('할 일 목록은 원문 줄 번호를 든 체크박스가 된다', () => {
    const html = renderMarkdown('장보기\n\n- [ ] 우유\n- [x] 빵\n  - [ ] 잼');
    expect(html).toContain('<input type="checkbox" class="task-box" data-task-line="2" aria-label="할 일 완료"> 우유');
    expect(html).toContain('data-task-line="3" checked');
    expect(html).toContain('data-task-line="4"');
    expect(html).toContain('class="task"');
  });

  test('체크를 누르면 그 줄의 [ ] 와 [x] 만 바뀐다', () => {
    const src = '장보기\n\n- [ ] 우유 [ ] 두 개\n> 1. [x] 인용 속 할 일';
    expect(toggleTask(src, 2)).toBe('장보기\n\n- [x] 우유 [ ] 두 개\n> 1. [x] 인용 속 할 일');
    expect(toggleTask(src, 3)).toBe('장보기\n\n- [ ] 우유 [ ] 두 개\n> 1. [ ] 인용 속 할 일');
    expect(toggleTask(src, 0)).toBeNull();
    expect(toggleTask(src, 99)).toBeNull();
  });

  test("'2026. 12. 3. 회의' 같은 날짜 줄은 번호 목록이 되지 않는다", () => {
    const html = renderMarkdown('2026. 12. 3. 회의\n12. 3. 할 일');
    expect(html).not.toContain('<ol');
    expect(html).toContain('2026. 12. 3. 회의');
    expect(renderMarkdown('1. 하나\n2. 둘')).toContain('<ol');
  });
});

describe('목록 이어 쓰기', () => {
  test('글머리표·번호·할 일·인용을 다음 줄에 잇는다', () => {
    expect(enter('- 우유|')).toBe('- 우유\n- |');
    expect(enter('  * 들여쓴 항목|')).toBe('  * 들여쓴 항목\n  * |');
    expect(enter('9. 아홉|')).toBe('9. 아홉\n10. |');
    expect(enter('1) 첫째|')).toBe('1) 첫째\n2) |');
    expect(enter('- [x] 끝난 일|')).toBe('- [x] 끝난 일\n- [ ] |');
    expect(enter('> 인용|')).toBe('> 인용\n> |');
  });

  test('줄 가운데서 누르면 뒤쪽 글을 새 항목으로 나눈다', () => {
    expect(enter('- 우유|빵')).toBe('- 우유\n- |빵');
  });

  test('빈 항목에서 누르면 표시를 지우고 목록을 끝낸다', () => {
    expect(enter('- 우유\n- |')).toBe('- 우유\n|');
    expect(enter('- 우유\n- [ ] |')).toBe('- 우유\n|');
  });

  test('목록이 아니거나 표시 앞에 커서가 있으면 평소처럼 줄바꿈한다', () => {
    expect(enter('그냥 글|')).toBeNull();
    expect(enter('|- 우유')).toBeNull();
    expect(enter('-> 화살표|')).toBeNull();
    expect(enter('2026. 12. 3. 회의|')).toBeNull();
    expect(enter('2026. 계획|')).toBeNull();
  });
});

describe('목록·파일 이름에 보이는 맨글', () => {
  test('제목 대신 쓰는 첫 줄은 Markdown 표시를 뺀다', () => {
    expect(firstLine('# 회의록\n본문')).toBe('회의록');
    expect(firstLine('```\ncode\n```')).toBe('code');
    expect(firstLine('---\n- [ ] **우유** 사기')).toBe('우유 사기');
    expect(firstLine('> [링크 글](https://x.test) 참고')).toBe('링크 글 참고');
    expect(firstLine('#2F4BD1 계열로 통일')).toBe('#2F4BD1 계열로 통일');
    expect(firstLine('2026. 12. 3. 회의')).toBe('2026. 12. 3. 회의');
  });

  test('미리보기는 줄마다 표시를 빼고 한 줄로 잇는다', () => {
    expect(preview('# 장보기\n\n- [ ] 우유\n- [x] `빵`')).toBe('장보기 우유 빵');
  });
});

describe('Markdown 내보내기', () => {
  const memo: Memo = {
    id: 7,
    body: '# 큰 제목\n본문\n```sh\n# 주석은 그대로\n```\n###### 여섯',
    title: null,
    titleSource: null,
    createdAt: Date.UTC(2026, 11, 3, 5, 0, 0),
    updatedAt: Date.UTC(2026, 11, 3, 6, 0, 0),
    revision: 1,
  } as Memo;

  test('파일 하나로 모을 때 메모 안 제목은 두 단계 낮추고 코드 안은 그대로 둔다', () => {
    expect(demoteHeadings(memo.body)).toBe('### 큰 제목\n본문\n```sh\n# 주석은 그대로\n```\n###### 여섯');
    const md = renderSingle([{ memo, tags: [{ id: 1, name: '회의 메모', source: 'ai' }] }], memo.updatedAt);
    expect(md).toContain('## 큰 제목\n');
    expect(md).toContain('### 큰 제목\n본문');
    expect(md).toContain('- 태그: #회의_메모');
  });

  test('메모별 파일은 본문을 적은 그대로 두고 태그는 Obsidian 형식으로', () => {
    const file = renderMemoFile(memo, [{ id: 1, name: '회의 메모', source: 'ai' }]);
    expect(file).toContain('tags: ["회의_메모"]');
    expect(file.endsWith(memo.body + '\n')).toBe(true);
  });
});
