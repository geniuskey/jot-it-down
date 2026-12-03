import { firstPlainLine, plainPreview } from '../shared/plain.ts';
import type { Segment } from '../shared/types.ts';

/** 저장 전 본문 정리: 줄바꿈을 LF로, 앞쪽 빈 줄과 끝 공백만 걷어 낸다. 내용은 그대로 둔다. */
export function normalizeBody(raw: string): string {
  return raw
    .normalize('NFC')
    .replace(/\r\n?/g, '\n')
    .replace(/^(?:[ \t　]*\n)+/, '')
    .replace(/\s+$/u, '');
}

export function isBlank(s: string): boolean {
  return s.replace(/[\s​‌‍﻿]/gu, '').length === 0;
}

/** 대소문자 구분 없는 비교용 접기. */
export function fold(s: string): string {
  return s.toLowerCase();
}

export function cpLength(s: string): number {
  let n = 0;
  for (const _ of s) n++;
  return n;
}

export function truncateCp(s: string, max: number, ellipsis = '…'): string {
  const cps = [...s];
  return cps.length <= max ? s : cps.slice(0, max).join('') + ellipsis;
}

/** 공백으로 나눈 검색어. 각 조각은 글자 그대로 일치해야 한다(AND). */
export function splitTerms(query: string): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  for (const t of query.normalize('NFC').split(/\s+/u)) {
    if (!t) continue;
    const f = fold(t);
    if (seen.has(f)) continue;
    seen.add(f);
    out.push(t);
    if (out.length >= 8) break;
  }
  return out;
}

interface FoldMap {
  folded: string;
  /** folded 의 i번째 코드 유닛이 원문에서 시작하는 위치 */
  starts: number[];
  /** … 원문에서 끝나는 위치(배타) */
  ends: number[];
}

function foldWithMap(s: string): FoldMap {
  let folded = '';
  const starts: number[] = [];
  const ends: number[] = [];
  for (let i = 0; i < s.length; ) {
    const cp = s.codePointAt(i)!;
    const ch = String.fromCodePoint(cp);
    const f = fold(ch);
    for (let k = 0; k < f.length; k++) {
      starts.push(i);
      ends.push(i + ch.length);
    }
    folded += f;
    i += ch.length;
  }
  return { folded, starts, ends };
}

export type Range = [start: number, end: number];

/** 본문에서 검색어가 나타나는 모든 범위(원문 기준, 겹치면 합침). */
export function findRanges(body: string, terms: string[]): Range[] {
  if (!terms.length) return [];
  const { folded, starts, ends } = foldWithMap(body);
  const ranges: Range[] = [];
  for (const term of terms) {
    const ft = fold(term);
    if (!ft) continue;
    let from = 0;
    for (;;) {
      const idx = folded.indexOf(ft, from);
      if (idx === -1) break;
      ranges.push([starts[idx], ends[idx + ft.length - 1]]);
      from = idx + ft.length;
    }
  }
  ranges.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: Range[] = [];
  for (const r of ranges) {
    const last = merged[merged.length - 1];
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1]);
    else merged.push([r[0], r[1]]);
  }
  return merged;
}

export function containsAll(body: string, terms: string[]): boolean {
  const f = fold(body);
  return terms.every((t) => f.includes(fold(t)));
}

function isLowSurrogate(code: number): boolean {
  return code >= 0xdc00 && code <= 0xdfff;
}

/** 가운데가 서로게이트 쌍을 자르지 않도록 위치를 맞춘다. */
function snap(s: string, i: number): number {
  if (i > 0 && i < s.length && isLowSurrogate(s.charCodeAt(i))) return i - 1;
  return i;
}

function pushText(out: Segment[], text: string, hit: boolean) {
  if (!text) return;
  if (hit) {
    out.push({ t: text.replace(/\n+/g, ' '), h: true });
    return;
  }
  const parts = text.split(/\n+/);
  parts.forEach((p, i) => {
    if (i > 0) {
      const last = out[out.length - 1];
      if (last && !last.br) out.push({ t: '\n', br: true });
    }
    if (p) out.push({ t: p });
  });
}

/**
 * 첫 일치 위치 주변 문장을 잘라 강조 조각으로 만든다.
 * 일치가 없으면 본문 앞부분을 돌려준다.
 */
export function buildSnippet(body: string, ranges: Range[], opts: { before?: number; max?: number } = {}): Segment[] {
  const before = opts.before ?? 36;
  const max = opts.max ?? 160;
  const out: Segment[] = [];
  if (!ranges.length) {
    const end = snap(body, Math.min(body.length, max));
    pushText(out, body.slice(0, end), false);
    if (end < body.length) out.push({ t: '…' });
    return out;
  }
  const first = ranges[0];
  let start = Math.max(0, first[0] - before);
  const nl = body.lastIndexOf('\n', first[0] - 1);
  if (nl >= start) {
    start = nl + 1;
  } else if (start > 0) {
    const sp = body.slice(start, first[0]).search(/\s/u);
    if (sp !== -1 && sp < 10) start += sp + 1;
  }
  start = snap(body, start);
  let end = Math.max(first[1], Math.min(body.length, start + max));
  end = snap(body, end);

  if (start > 0) out.push({ t: '…' });
  let pos = start;
  for (const [rs, re] of ranges) {
    if (re <= start) continue;
    if (rs >= end) break;
    const s = Math.max(rs, start);
    const e = Math.min(re, end);
    pushText(out, body.slice(pos, s), false);
    pushText(out, body.slice(s, e), true);
    pos = e;
  }
  pushText(out, body.slice(pos, end), false);
  if (end < body.length) out.push({ t: '…' });
  // 앞뒤 줄바꿈 표시는 의미가 없으니 뺀다.
  while (out.length && out[out.length - 1].br) out.pop();
  const firstReal = out.findIndex((s) => !s.br && s.t !== '…');
  if (firstReal > 0) {
    for (let i = firstReal - 1; i >= 0; i--) if (out[i].br) out.splice(i, 1);
  }
  return out;
}

/** 목록 미리보기: Markdown 표시를 걷어 낸 한 줄. */
export function preview(body: string, max = 140): string {
  return plainPreview(body, max);
}

/** 제목 대신 쓰는 첫 줄: Markdown 표시(# - [ ] > 등)를 걷어 낸다. */
export function firstLine(body: string, max = 80): string {
  return firstPlainLine(body, max);
}

/** 한 줄로 만들고 길이를 자른다. */
export function oneLine(s: string, max: number): string {
  return truncateCp(s.replace(/\s+/gu, ' ').trim(), max);
}

/** 화면에 보일 태그 이름. 비면 null. */
export function cleanTagName(raw: string): string | null {
  let s = raw.normalize('NFC').replace(/^[#＃\s]+/u, '').replace(/[\s]+/gu, ' ').trim();
  s = s.replace(/[,，;；.。]+$/u, '').trim();
  if (!s) return null;
  return truncateCp(s, 30, '');
}

/** 같은 태그인지 가리는 키: 대소문자·공백·구분 기호를 무시한다. */
export function tagNorm(name: string): string {
  return name.normalize('NFC').toLowerCase().replace(/[\s_\-·.]+/gu, '');
}

function pad(n: number, w = 2): string {
  return String(n).padStart(w, '0');
}

/** 로컬 시간대 ISO 8601 (예: 2026-12-03T14:22:05+09:00) */
export function isoLocal(ms: number): string {
  const d = new Date(ms);
  const off = -d.getTimezoneOffset();
  const sign = off >= 0 ? '+' : '-';
  const abs = Math.abs(off);
  return (
    `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}` +
    `T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}` +
    `${sign}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`
  );
}

export function dateLocal(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
