import { mkdirSync, renameSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import type { ExportResult, Memo, TagRef } from '../shared/types.ts';
import type { Store } from './store.ts';
import { dateLocal, firstLine, isoLocal, truncateCp } from './text.ts';

type Row = { memo: Memo; tags: TagRef[] };

function heading(memo: Memo): string {
  return truncateCp((memo.title ?? firstLine(memo.body)).replace(/\s+/g, ' ').trim(), 80) || `메모 ${memo.id}`;
}

/**
 * 파일 하나로 모을 때 메모 안의 제목(#)을 두 단계 낮춘다: 메모마다 `##` 제목 아래에 들어가도록.
 * 코드 울타리(``` ~~~) 안은 건드리지 않는다. 6단계를 넘으면 6단계로 둔다.
 */
export function demoteHeadings(body: string, by = 2): string {
  let fence: string | null = null;
  return body
    .split('\n')
    .map((line) => {
      const f = /^\s{0,3}(`{3,}|~{3,})/.exec(line);
      if (f) {
        if (!fence) fence = f[1];
        else if (f[1][0] === fence[0] && f[1].length >= fence.length && !line.trim().slice(f[1].length).trim()) fence = null;
        return line;
      }
      if (fence) return line;
      const h = /^( {0,3})(#{1,6})([ \t]|$)/.exec(line);
      if (!h) return line;
      const level = Math.min(6, h[2].length + by);
      return h[1] + '#'.repeat(level) + line.slice(h[1].length + h[2].length);
    })
    .join('\n');
}

/** Obsidian 등에서 쓰는 태그 이름: 공백은 _ 로. */
function tagWord(name: string): string {
  return name.replace(/\s+/g, '_');
}

/** 모든 메모를 Markdown 파일 하나로. 메모마다 시각과 태그를 적고, 본문 안 제목만 두 단계 낮춘다. */
export function renderSingle(rows: Row[], exportedAt: number): string {
  const out: string[] = [];
  out.push('# 일단적어 메모 내보내기', '');
  out.push(`- 내보낸 시각: ${isoLocal(exportedAt)}`, `- 메모 수: ${rows.length}`, '');
  for (const { memo, tags } of rows) {
    out.push('---', '');
    out.push(`## ${heading(memo)}`, '');
    out.push(`- 번호: ${memo.id}`);
    out.push(`- 작성: ${isoLocal(memo.createdAt)}`);
    out.push(`- 수정: ${isoLocal(memo.updatedAt)}`);
    out.push(`- 태그: ${tags.length ? tags.map((t) => `#${tagWord(t.name)}`).join(' ') : '(없음)'}`);
    out.push('', demoteHeadings(memo.body), '');
  }
  return out.join('\n');
}

function yamlString(s: string): string {
  return JSON.stringify(s);
}

/** 메모 하나를 front matter 가 있는 Markdown 으로(Obsidian 등에서 바로 읽힘). 본문은 적은 그대로. */
export function renderMemoFile(memo: Memo, tags: TagRef[]): string {
  const fm = [
    '---',
    `id: ${memo.id}`,
    ...(memo.title ? [`title: ${yamlString(memo.title)}`] : []),
    `created: ${isoLocal(memo.createdAt)}`,
    `updated: ${isoLocal(memo.updatedAt)}`,
    `tags: [${tags.map((t) => yamlString(tagWord(t.name))).join(', ')}]`,
    '---',
    '',
  ];
  return fm.join('\n') + memo.body + '\n';
}

const RESERVED = /^(con|prn|aux|nul|com\d|lpt\d)$/i;

/** Windows 에서 쓸 수 있는 파일 이름. */
export function safeFileName(s: string, max = 60): string {
  let name = s
    .replace(/[<>:"/\\|?*\u0000-\u001f]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  name = truncateCp(name, max, '').replace(/[. ]+$/, '');
  if (!name || RESERVED.test(name)) name = `_${name}`;
  return name;
}

function writeAtomic(path: string, content: string) {
  mkdirSync(dirname(path), { recursive: true });
  const tmp = `${path}.${process.pid}.tmp`;
  writeFileSync(tmp, content, 'utf8');
  renameSync(tmp, path);
}

export function exportMarkdown(store: Store, mode: 'single' | 'folder', target: string, now = Date.now()): ExportResult {
  const rows = store.exportRows();
  if (mode === 'single') {
    writeAtomic(target, renderSingle(rows, now));
    return { path: target, count: rows.length };
  }
  mkdirSync(target, { recursive: true });
  const used = new Set<string>();
  for (const { memo, tags } of rows) {
    const base = `${dateLocal(memo.createdAt)} ${String(memo.id).padStart(4, '0')} ${safeFileName(heading(memo), 50)}`;
    let name = `${base}.md`;
    for (let i = 2; used.has(name.toLowerCase()); i++) name = `${base} (${i}).md`;
    used.add(name.toLowerCase());
    writeAtomic(join(target, name), renderMemoFile(memo, tags));
  }
  return { path: target, count: rows.length };
}
