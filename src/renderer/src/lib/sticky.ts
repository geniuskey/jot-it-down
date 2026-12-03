import type { StickyColor } from '@shared/types.ts';

/** 스티커 메모 색. 실제 색 값은 app.css 의 [data-note] 에 있다. */
export const STICKY_COLORS: { id: StickyColor; name: string }[] = [
  { id: 'yellow', name: '노랑' },
  { id: 'green', name: '초록' },
  { id: 'pink', name: '분홍' },
  { id: 'purple', name: '보라' },
  { id: 'blue', name: '파랑' },
  { id: 'gray', name: '회색' },
  { id: 'charcoal', name: '먹색' },
];

export function isStickyColor(v: string | null | undefined): v is StickyColor {
  return STICKY_COLORS.some((c) => c.id === v);
}

export function colorName(c: StickyColor): string {
  return STICKY_COLORS.find((x) => x.id === c)?.name ?? c;
}
