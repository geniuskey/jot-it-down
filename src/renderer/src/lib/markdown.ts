// 메모 본문 Markdown 보기.
// - HTML 태그는 글자 그대로 보인다(html: false). 스크립트·이벤트 속성이 끼어들 수 없다.
// - 줄바꿈 하나도 줄바꿈으로 보인다(breaks): Markdown 을 모르고 적은 메모도 적은 모양 그대로.
// - http(s)·mailto 로 시작하는 주소만 링크로 만든다(readme.md 같은 글자는 링크가 아니다).
// - `- [ ] 할 일` 은 누를 수 있는 체크박스가 되고, 원문 줄 번호(data-task-line)를 들고 있다.
// - 블록마다 원문 줄 번호(data-line)를 달아, 누른 자리에서 바로 고칠 수 있게 한다.
import MarkdownIt, { type Token } from 'markdown-it';

const md = new MarkdownIt({ html: false, linkify: true, breaks: true, typographer: false });
md.linkify.set({ fuzzyLink: false, fuzzyEmail: false, fuzzyIP: false });

const TASK = /^\[([ xX])\](?=[ \t]|$)[ \t]?/;

md.core.ruler.push('jot_blocks', (state) => {
  const tokens: Token[] = state.tokens;
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    if (t.map && t.block && t.nesting !== -1) t.attrSet('data-line', String(t.map[0]));

    // list_item_open → paragraph_open → inline("[ ] …")
    if (t.type !== 'inline' || i < 2) continue;
    const item = tokens[i - 2];
    if (tokens[i - 1].type !== 'paragraph_open' || item.type !== 'list_item_open' || !item.map) continue;
    const first = t.children?.[0];
    const m = first?.type === 'text' ? TASK.exec(first.content) : null;
    if (!first || !m) continue;
    first.content = first.content.slice(m[0].length);
    const box = new state.Token('jot_task', 'input', 0);
    box.meta = { checked: m[1] !== ' ', line: item.map[0] };
    t.children!.unshift(box);
    item.attrJoin('class', 'task');
  }
});

md.renderer.rules.jot_task = (tokens, idx) => {
  const { checked, line } = tokens[idx].meta as { checked: boolean; line: number };
  return `<input type="checkbox" class="task-box" data-task-line="${line}"${checked ? ' checked' : ''} aria-label="할 일 완료"> `;
};

// 그림은 불러오지 않는다(첨부는 지원하지 않고, 외부 그림은 CSP 로 막힌다): 링크로 보여 준다.
md.renderer.rules.image = (tokens, idx) => {
  const t = tokens[idx];
  const src = md.utils.escapeHtml(String(t.attrGet('src') ?? ''));
  const alt = md.utils.escapeHtml(t.content || src);
  return `<a href="${src}" class="img-link">🖼 ${alt}</a>`;
};

// '2026. 12. 3. 회의', '12. 3. 할 일' 처럼 줄머리에 번호가 잇달아 오는 것은 날짜다:
// 그대로 두면 번호 목록 안의 번호 목록이 되므로, 보여 줄 때만 첫 마침표를 글자로 바꾼다(원문은 그대로).
const DATE_LIKE = /^([ \t]*(?:>[ \t]?)*[ \t]*(?:[-*+][ \t]+)?)(\d{1,9})([.)])(?=[ \t]+\d{1,9}[.)](?:[ \t]|$))/gm;

export function renderMarkdown(src: string): string {
  return md.render(src.replace(DATE_LIKE, '$1$2\\$3'));
}

const TASK_LINE = /^(\s*(?:>\s?)*\s*(?:[-*+]|\d{1,9}[.)])[ \t]+)\[([ xX])\]/;

/** `line` 번째 줄(0부터)의 할 일 체크를 뒤집은 본문. 그 줄이 할 일이 아니면 null. */
export function toggleTask(src: string, line: number): string | null {
  const lines = src.split('\n');
  const l = lines[line];
  const m = l == null ? null : TASK_LINE.exec(l);
  if (!m) return null;
  lines[line] = m[1] + (m[2] === ' ' ? '[x]' : '[ ]') + l.slice(m[0].length);
  return lines.join('\n');
}

/** 링크로 열어도 되는 주소인지(브라우저로 넘긴다). */
export function isExternalUrl(href: string): boolean {
  return /^(https?:|mailto:)/i.test(href);
}

/** Markdown 보기에서 누른 자리에 해당하는 원문 위치(대략): 블록의 줄 번호와 누른 글자 앞뒤 몇 글자로 맞춘다. */
export function sourceOffsetAt(body: string, e: MouseEvent): number {
  const block = (e.target as HTMLElement).closest<HTMLElement>('[data-line]');
  if (!block) return body.length;
  const lines = body.split('\n');
  const lineNo = Math.min(Number(block.dataset.line) || 0, lines.length - 1);
  let base = 0;
  for (let i = 0; i < lineNo; i++) base += lines[i].length + 1;
  const pos = document.caretPositionFromPoint?.(e.clientX, e.clientY);
  if (pos && pos.offsetNode.nodeType === Node.TEXT_NODE) {
    const text = pos.offsetNode.textContent ?? '';
    const before = text.slice(Math.max(0, pos.offset - 16), pos.offset);
    const after = text.slice(pos.offset, pos.offset + 16);
    const i = before ? body.indexOf(before, base) : -1;
    if (i >= 0) return i + before.length;
    const j = after ? body.indexOf(after, base) : -1;
    if (j >= 0) return j;
  }
  return base + lines[lineNo].length;
}
