const WEEK = ['일', '월', '화', '수', '목', '금', '토'];

function time(d: Date): string {
  const h = d.getHours();
  const m = String(d.getMinutes()).padStart(2, '0');
  return `${h < 12 ? '오전' : '오후'} ${h % 12 === 0 ? 12 : h % 12}:${m}`;
}

function sameDay(a: Date, b: Date) {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

/** 목록용 짧은 날짜: 방금 / 12분 전 / 오늘 오후 2:22 / 어제 … / 12월 3일 / 2025. 12. 3. */
export function shortDate(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const n = new Date(now);
  const diff = now - ms;
  if (diff >= 0 && diff < 60_000) return '방금';
  if (diff >= 0 && diff < 3_600_000) return `${Math.floor(diff / 60_000)}분 전`;
  if (sameDay(d, n)) return `오늘 ${time(d)}`;
  const y = new Date(now - 86_400_000);
  if (sameDay(d, y)) return `어제 ${time(d)}`;
  if (d.getFullYear() === n.getFullYear()) return `${d.getMonth() + 1}월 ${d.getDate()}일`;
  return `${d.getFullYear()}. ${d.getMonth() + 1}. ${d.getDate()}.`;
}

/** 상세 날짜: 2026년 12월 3일 (목) 오후 2:22 */
export function fullDate(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}년 ${d.getMonth() + 1}월 ${d.getDate()}일 (${WEEK[d.getDay()]}) ${time(d)}`;
}

export function firstLine(body: string, max = 80): string {
  const line = body.split('\n').find((l) => l.trim()) ?? '';
  const t = line.trim();
  return [...t].length > max ? [...t].slice(0, max).join('') + '…' : t;
}

export function displayTitle(m: { title: string | null; preview?: string; body?: string; firstLine?: string }): string {
  if (m.title) return m.title;
  if (m.firstLine) return m.firstLine;
  if (m.body) return firstLine(m.body);
  return m.preview ?? '';
}
