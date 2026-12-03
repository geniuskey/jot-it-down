// Markdown 목록을 쓰기 편하게: 목록 줄에서 Enter 를 누르면 다음 줄에 같은 표시를 이어 준다.
//   "- 우유|"      → "- 우유\n- |"
//   "1. 하나|"     → "1. 하나\n2. |"
//   "- [x] 끝|"    → "- [x] 끝\n- [ ] |"
//   "> 인용|"      → "> 인용\n> |"
//   "- |" (빈 항목) → "|"  (목록 끝내기)
import { composing } from './keys.ts';

export interface TextEdit {
  from: number;
  to: number;
  text: string;
}

// 번호는 1~3자리만, 그리고 '12. 3. …' 처럼 번호가 잇달아 오면(날짜) 목록으로 보지 않는다.
const ITEM = /^([ \t]*)(?:([-*+])|(\d{1,3})([.)])(?![ \t]+\d+[.)](?:[ \t]|$)))([ \t]+)(\[[ xX]\][ \t]+)?/;
const QUOTE = /^([ \t]*(?:>[ \t]?)+)/;

/** Enter 를 눌렀을 때 바꿀 내용. 목록·인용 줄이 아니면 null(평소처럼 줄바꿈). */
export function listContinuation(value: string, start: number, end: number): TextEdit | null {
  const lineStart = value.lastIndexOf('\n', start - 1) + 1;
  const nl = value.indexOf('\n', end);
  const lineEnd = nl === -1 ? value.length : nl;
  const line = value.slice(lineStart, lineEnd);

  let prefix: string;
  let next: string;
  const item = ITEM.exec(line);
  if (item) {
    const [whole, indent, bullet, num, delim, gap, task] = item;
    prefix = whole;
    next = indent + (bullet ?? `${Number(num) + 1}${delim}`) + gap + (task ? '[ ] ' : '');
  } else {
    const q = QUOTE.exec(line);
    if (!q) return null;
    prefix = q[1];
    next = q[1].endsWith(' ') || q[1].endsWith('\t') ? q[1] : `${q[1]} `;
  }

  // 표시 안쪽(예: "- " 의 앞)에 커서가 있으면 평소처럼 줄바꿈한다.
  if (start < lineStart + prefix.length) return null;

  // 표시만 있고 글이 없는 항목: 표시를 지우고 목록을 끝낸다.
  if (start === end && !line.slice(prefix.length).trim()) {
    return { from: lineStart, to: lineEnd, text: '' };
  }
  return { from: start, to: end, text: `\n${next}` };
}

/** 고친 내용을 실행 취소(Ctrl+Z)가 되도록 넣는다. input 이벤트도 함께 일어난다. */
export function applyEdit(ta: HTMLTextAreaElement, edit: TextEdit) {
  ta.focus();
  ta.setSelectionRange(edit.from, edit.to);
  const done = edit.text
    ? document.execCommand('insertText', false, edit.text)
    : edit.from === edit.to || document.execCommand('delete');
  if (!done) {
    ta.setRangeText(edit.text, edit.from, edit.to, 'end');
    ta.dispatchEvent(new Event('input', { bubbles: true }));
  }
}

/** textarea keydown 에서 부른다: 목록을 이었으면 true. 한글 조합 중이거나 조합키가 눌렸으면 손대지 않는다. */
export function handleListEnter(e: KeyboardEvent, ta: HTMLTextAreaElement): boolean {
  if (e.key !== 'Enter' || composing(e) || e.shiftKey || e.ctrlKey || e.metaKey || e.altKey) return false;
  const edit = listContinuation(ta.value, ta.selectionStart, ta.selectionEnd);
  if (!edit) return false;
  e.preventDefault();
  applyEdit(ta, edit);
  return true;
}
