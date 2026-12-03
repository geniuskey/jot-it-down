// Markdown 으로 쓴 본문에서 목록·제목·파일 이름에 보일 맨글을 뽑는다.
// 본문 자체는 바꾸지 않는다(검색·강조는 원문 그대로를 쓴다).

const FENCE = /^\s{0,3}(```|~~~)/;
const RULE = /^\s{0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;

/** 한 줄에서 줄머리 표시(인용 >, 제목 #, 목록 -·1., 할 일 [ ])와 흔한 꾸밈(**, ~~, `, 링크)을 걷어 낸다. */
export function plainLine(line: string): string {
  let s = line.trim();
  s = s.replace(/^(?:>[ \t]?)+/, '');
  s = s.replace(/^#{1,6}[ \t]+/, '');
  // 번호 목록은 1~3자리만: '2026. 12. 3. 회의' 같은 날짜는 그대로 둔다.
  s = s.replace(/^(?:[-*+]|\d{1,3}[.)](?![ \t]+\d+[.)](?:[ \t]|$)))[ \t]+/, '');
  s = s.replace(/^\[[ xX]\][ \t]+/, '');
  s = s
    .replace(/\*\*(.+?)\*\*/g, '$1')
    .replace(/~~(.+?)~~/g, '$1')
    .replace(/`([^`\n]+)`/g, '$1')
    .replace(/!?\[([^\]\n]*)\]\([^)\n]*\)/g, '$1');
  return s.replace(/\s+/gu, ' ').trim();
}

/** 코드 울타리(```)나 가로줄(---)처럼 글이 없는 줄인지. */
function isDecor(line: string): boolean {
  return FENCE.test(line) || RULE.test(line);
}

function truncate(s: string, max: number, ellipsis: string): string {
  const cps = [...s];
  return cps.length <= max ? s : cps.slice(0, max).join('') + ellipsis;
}

/** 글이 있는 첫 줄의 맨글(제목이 없을 때 제목 대신 쓴다). */
export function firstPlainLine(body: string, max = 80, ellipsis = '…'): string {
  for (const line of body.split('\n')) {
    if (isDecor(line)) continue;
    const p = plainLine(line);
    if (p) return truncate(p, max, ellipsis);
  }
  return '';
}

/** 본문 전체를 한 줄 맨글로(목록 미리보기). */
export function plainPreview(body: string, max = 140): string {
  const parts: string[] = [];
  let len = 0;
  for (const line of body.split('\n')) {
    if (isDecor(line)) continue;
    const p = plainLine(line);
    if (!p) continue;
    parts.push(p);
    len += p.length + 1;
    if (len > max * 2) break;
  }
  return truncate(parts.join(' '), max, '…');
}
