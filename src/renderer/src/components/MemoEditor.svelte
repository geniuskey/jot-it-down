<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import type { AiStatus, MemoDetail } from '@shared/types.ts';
  import { ApiError, errorMessage, isMac, rpc, shell } from '../lib/bridge.ts';
  import { firstLine, fullDate, shortDate, displayTitle } from '../lib/format.ts';
  import { composing, mod } from '../lib/keys.ts';
  import { isExternalUrl, renderMarkdown, sourceOffsetAt, toggleTask } from '../lib/markdown.ts';
  import { handleListEnter } from '../lib/mdedit.ts';

  interface Props {
    detail: MemoDetail;
    highlight: string | null;
    ai: AiStatus | null;
    onopen: (id: number) => void;
    ondelete: (id: number) => void;
    onhighlightdone: () => void;
    onerror: (msg: string) => void;
  }
  let { detail, highlight, ai, onopen, ondelete, onhighlightdone, onerror }: Props = $props();

  let body = $state('');
  let title = $state('');
  let tagInput = $state('');
  let saveState = $state<'saved' | 'dirty' | 'saving' | 'error'>('saved');
  let saveError = $state('');
  /** false: Markdown 으로 보여 주기, true: 원문 고치기 */
  let editing = $state(false);
  let textarea: HTMLTextAreaElement;
  let viewEl = $state<HTMLDivElement>();

  let memoId: number | null = null;
  let dirty = false;
  let titleFocused = false;
  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let saving: Promise<unknown> = Promise.resolve();

  const memo = $derived(detail.memo);
  const modKey = isMac ? '⌘' : 'Ctrl';
  const html = $derived(renderMarkdown(body));

  $effect(() => {
    const d = detail;
    untrack(() => sync(d));
  });

  $effect(() => {
    const q = highlight;
    if (q) untrack(() => void selectMatch(q));
  });

  function sync(d: MemoDetail) {
    if (d.memo.id !== memoId) {
      if (dirty && memoId != null) void persist(memoId, body);
      memoId = d.memo.id;
      body = d.memo.body;
      title = d.memo.title ?? '';
      dirty = false;
      saveState = 'saved';
      saveError = '';
      tagInput = '';
      editing = false;
      void tick().then(() => {
        if (textarea) textarea.scrollTop = 0;
        if (viewEl) viewEl.scrollTop = 0;
      });
    } else {
      // 같은 메모가 새로 고쳐짐(AI 제목·태그 등): 쓰고 있는 본문은 건드리지 않는다.
      if (!dirty && d.memo.body !== body && document.activeElement !== textarea) body = d.memo.body;
      if (!titleFocused) title = d.memo.title ?? '';
    }
  }

  async function selectMatch(q: string) {
    await tick();
    const term = q.split(/\s+/).filter(Boolean).sort((a, b) => b.length - a.length)[0];
    if (!term || !textarea) return onhighlightdone();
    const idx = body.toLowerCase().indexOf(term.toLowerCase());
    if (idx >= 0) await edit(idx, idx + term.length);
    onhighlightdone();
  }

  /** 원문 고치기로 바꾸고 [start, end) 를 선택한다. */
  async function edit(start = body.length, end = start) {
    editing = true;
    await tick();
    textarea.focus();
    textarea.setSelectionRange(start, end);
    // 선택한 줄이 보이도록 대략적인 위치로 스크롤
    const line = body.slice(0, start).split('\n').length - 1;
    const lh = parseFloat(getComputedStyle(textarea).lineHeight) || 26;
    textarea.scrollTop = Math.max(0, line * lh - textarea.clientHeight / 3);
  }

  function view() {
    editing = false;
    void flush();
  }

  function onViewClick(e: MouseEvent) {
    const target = e.target as HTMLElement;
    // 할 일 체크: 원문의 [ ] ↔ [x] 를 바꾸고 바로 저장한다.
    if (target instanceof HTMLInputElement && target.dataset.taskLine != null) {
      e.preventDefault();
      const next = toggleTask(body, Number(target.dataset.taskLine));
      if (next != null) {
        body = next;
        dirty = true;
        void flush();
      }
      return;
    }
    const link = target.closest('a');
    if (link) {
      e.preventDefault();
      const href = link.getAttribute('href') ?? '';
      if (isExternalUrl(href)) void shell('openExternal', { url: href }).catch((err) => onerror(errorMessage(err)));
      return;
    }
    // 글자를 끌어 고르는 중(복사하려고)이면 고치기로 바꾸지 않는다.
    if (window.getSelection()?.toString()) return;
    void edit(sourceOffsetAt(body, e));
  }

  function onViewKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && e.target === e.currentTarget) {
      e.preventDefault();
      void edit();
    }
  }

  function onBodyKey(e: KeyboardEvent) {
    if (handleListEnter(e, textarea)) return;
    if (e.key === 'Escape' && !composing(e)) {
      e.preventDefault();
      view();
      void tick().then(() => viewEl?.focus());
    }
  }

  function onBodyBlur() {
    void flush();
    // 창이 뒤로 갈 때는 그대로 두고, 창 안에서 다른 곳을 누르면 보기로 돌아간다.
    if (document.hasFocus()) editing = false;
  }

  function onBodyInput() {
    dirty = true;
    saveState = 'dirty';
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => void flush(), 700);
  }

  export function flush(): Promise<unknown> {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    if (!dirty || memoId == null) return saving;
    return persist(memoId, body);
  }

  function persist(id: number, text: string): Promise<unknown> {
    const run = async () => {
      if (!text.trim()) {
        if (id === memoId) {
          saveState = 'error';
          saveError = '본문이 비면 저장하지 않아요. 메모를 지우려면 삭제를 누르세요.';
        }
        return;
      }
      if (id === memoId) saveState = 'saving';
      try {
        await rpc('memo.update', { id, body: text });
        if (id === memoId && text === body) {
          dirty = false;
          saveState = 'saved';
          saveError = '';
        }
      } catch (e) {
        const msg = e instanceof ApiError && e.code === 'NOT_FOUND' ? '이미 지운 메모입니다.' : errorMessage(e);
        if (id === memoId) {
          saveState = 'error';
          saveError = `저장하지 못했습니다: ${msg}`;
        } else {
          onerror(`이전 메모를 저장하지 못했습니다: ${msg}`);
        }
      }
    };
    saving = saving.then(run, run);
    return saving;
  }

  async function commitTitle() {
    titleFocused = false;
    const next = title.replace(/\s+/g, ' ').trim();
    if (next === (memo.title ?? '')) return;
    try {
      await rpc('memo.setTitle', { id: memo.id, title: next || null });
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  function onTitleKey(e: KeyboardEvent) {
    if (composing(e)) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      (e.currentTarget as HTMLInputElement).blur();
    } else if (e.key === 'Escape') {
      title = memo.title ?? '';
      (e.currentTarget as HTMLInputElement).blur();
    }
  }

  async function addTag() {
    const name = tagInput.trim();
    if (!name) return;
    try {
      await rpc('memo.addTag', { id: memo.id, name });
      tagInput = '';
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  function onTagKey(e: KeyboardEvent) {
    if (composing(e)) return;
    if (e.key === 'Enter' || e.key === ',') {
      e.preventDefault();
      void addTag();
    }
  }

  async function removeTag(tagId: number) {
    try {
      await rpc('memo.removeTag', { id: memo.id, tagId });
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  async function hideRelated(relatedId: number) {
    try {
      await rpc('memo.hideRelated', { id: memo.id, relatedId });
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  async function openSticky() {
    await flush();
    try {
      await shell('openSticky', { memoId: memo.id });
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  async function removeSticky() {
    try {
      await rpc('sticky.remove', { memoId: memo.id });
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  async function retryAi() {
    try {
      await rpc('ai.retry', { id: memo.id });
    } catch (e) {
      onerror(errorMessage(e));
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (mod(e) && e.code === 'KeyS') {
      e.preventDefault();
      void flush();
    } else if (mod(e) && e.code === 'KeyE') {
      e.preventDefault();
      if (editing) view();
      else void edit();
    }
  }

  onMount(() => {
    const onBlur = () => void flush();
    window.addEventListener('blur', onBlur);
    window.addEventListener('beforeunload', onBlur);
    return () => {
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('beforeunload', onBlur);
      void flush();
    };
  });
</script>

<svelte:window onkeydown={onKeydown} />

<article class="editor" data-testid="editor">
  <header class="head">
    <div class="title-row">
      <input
        class="title"
        bind:value={title}
        onfocus={() => (titleFocused = true)}
        onblur={() => void commitTitle()}
        onkeydown={onTitleKey}
        placeholder={firstLine(body, 60) || '제목 없음'}
        aria-label="제목"
        data-testid="title-input"
      />
      {#if memo.titleSource === 'ai' && memo.title}
        <span class="badge ai" title="AI가 붙인 제목이에요. 고치면 그대로 유지돼요.">AI 제목</span>
      {/if}
      <button
        class="btn small ghost"
        onclick={() => void openSticky()}
        title="바탕화면에 포스트잇처럼 붙여 둬요"
        data-testid="open-sticky"
      >
        {memo.sticky?.open ? '스티커 앞으로' : '스티커로 띄우기'}
      </button>
      <button
        class="btn small ghost"
        onmousedown={(e) => e.preventDefault()}
        onclick={() => (editing ? view() : void edit())}
        title={`${editing ? 'Markdown으로 보기' : '원문 고치기'} (${modKey}+E)`}
        data-testid="toggle-edit"
      >
        {editing ? '보기' : '편집'}
      </button>
      <button class="btn small ghost danger" onclick={() => ondelete(memo.id)} title="메모 삭제" data-testid="delete">
        삭제
      </button>
    </div>
    <div class="meta">
      <span title="작성 시각">작성 {fullDate(memo.createdAt)}</span>
      {#if memo.updatedAt !== memo.createdAt}<span title="수정 시각">· 수정 {fullDate(memo.updatedAt)}</span>{/if}
      {#if memo.sticky}
        <span class="sticky-chip" data-note={memo.sticky.color} data-testid="sticky-chip">
          <span class="note-dot"></span>스티커 메모{memo.sticky.open ? '' : ' (닫힘)'}
          <button class="chip-x" onclick={() => void removeSticky()} title="스티커 떼기: 보통 메모로 돌아가요" aria-label="스티커 떼기">×</button>
        </span>
      {/if}
      <span class="save" class:err={saveState === 'error'} data-testid="save-state">
        {#if saveState === 'saving'}<span class="spin"></span> 저장 중
        {:else if saveState === 'dirty'}고치는 중…
        {:else if saveState === 'error'}{saveError}
        {:else}저장됨{/if}
      </span>
    </div>
  </header>

  {#if !editing}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="md view"
      bind:this={viewEl}
      onclick={onViewClick}
      onkeydown={onViewKey}
      role="article"
      tabindex="-1"
      aria-label="본문 (누르면 고칠 수 있어요)"
      data-testid="editor-view"
    >
      {#if body.trim()}
        {@html html}
      {:else}
        <p class="empty">비어 있어요. 눌러서 적으세요.</p>
      {/if}
    </div>
  {/if}
  <textarea
    class:hidden={!editing}
    bind:this={textarea}
    bind:value={body}
    oninput={onBodyInput}
    onkeydown={onBodyKey}
    onblur={onBodyBlur}
    spellcheck="false"
    aria-label="본문 (Markdown)"
    placeholder="Markdown으로 적을 수 있어요: # 제목, - 목록, - [ ] 할 일, **굵게**"
    data-testid="editor-body"
  ></textarea>

  <section class="side">
    <div class="tags">
      <span class="label">태그</span>
      {#each memo.tags as t (t.id)}
        <span class="chip" class:ai={t.source === 'ai'} title={t.source === 'ai' ? 'AI가 붙인 태그' : '직접 붙인 태그'}>
          #{t.name}
          <button class="chip-x" onclick={() => void removeTag(t.id)} aria-label={`${t.name} 태그 떼기`}>×</button>
        </span>
      {/each}
      <input
        class="tag-input"
        bind:value={tagInput}
        onkeydown={onTagKey}
        onblur={() => void addTag()}
        placeholder="+ 태그"
        aria-label="태그 추가"
      />
    </div>

    <div class="related" data-testid="related">
      <div class="label-row">
        <span class="label">관련 메모</span>
        {#if (memo.ai === 'pending' || memo.ai === 'running') && ai?.state !== 'offline'}
          <span class="state"><span class="spin"></span> 찾는 중…</span>
        {/if}
      </div>
      {#if memo.ai === 'off'}
        <p class="note">AI가 꺼져 있어요. 설정에서 Ollama를 연결하면 관련 메모를 찾고 제목·태그를 붙여 드려요.</p>
      {:else if memo.ai === 'failed'}
        <p class="note err">
          AI 처리에 실패했어요{detail.aiError ? `: ${detail.aiError}` : '.'}
          <button class="btn small" onclick={() => void retryAi()}>다시 시도</button>
        </p>
      {:else if memo.ai === 'pending' && ai?.state === 'offline'}
        <p class="note warn">Ollama 연결이 끊겨 기다리는 중이에요. 연결되면 이어서 처리해요.</p>
      {/if}
      {#each detail.related as r (r.id)}
        <div class="rel">
          <button class="rel-main" onclick={() => onopen(r.id)} data-testid="related-item">
            <span class="rel-title">{displayTitle(r)}</span>
            <span class="rel-reason">↳ {r.reason}</span>
          </button>
          <span class="rel-date">{shortDate(r.createdAt)}</span>
          <button class="rel-hide" onclick={() => void hideRelated(r.id)} title="이 추천 숨기기" aria-label="추천 숨기기">×</button>
        </div>
      {:else}
        {#if memo.ai === 'done'}
          <p class="note">근거가 충분한 관련 메모가 없어요.</p>
        {/if}
      {/each}
    </div>
  </section>
  <span class="sr-only">{modKey}+S 로 바로 저장</span>
</article>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--surface);
  }
  .head {
    padding: 16px 22px 8px;
  }
  .title-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .title {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: none;
    background: transparent;
    font-size: 20px;
    font-weight: 700;
    padding: 2px 0;
    border-bottom: 1px solid transparent;
  }
  .title:focus {
    border-bottom-color: var(--accent);
  }
  .title::placeholder {
    color: var(--faint);
    font-weight: 600;
  }
  .badge {
    font-size: 11px;
    padding: 2px 7px;
    border-radius: 999px;
    white-space: nowrap;
  }
  .badge.ai {
    background: var(--ai-soft);
    color: var(--ai);
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 4px;
    font-size: 12.5px;
    color: var(--muted);
  }
  .sticky-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    margin-left: 4px;
  }
  .save {
    margin-left: auto;
    color: var(--faint);
  }
  .save.err {
    color: var(--danger);
  }
  .view {
    flex: 1;
    min-height: 120px;
    overflow-y: auto;
    padding: 8px 22px 16px;
    cursor: text;
    outline: none;
  }
  .view .empty {
    color: var(--faint);
  }
  textarea.hidden {
    display: none;
  }
  textarea {
    flex: 1;
    min-height: 120px;
    resize: none;
    border: 0;
    outline: none;
    background: transparent;
    padding: 8px 22px 16px;
    font-size: 16px;
    line-height: 1.7;
    word-break: break-word;
  }
  .side {
    border-top: 1px solid var(--border);
    padding: 12px 22px 16px;
    max-height: 45%;
    overflow-y: auto;
    background: color-mix(in srgb, var(--surface-2) 45%, var(--surface));
  }
  .label {
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
    margin-right: 4px;
  }
  .tags {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .chip-x {
    border: 0;
    background: none;
    padding: 0 0 0 2px;
    color: var(--faint);
    font-size: 14px;
    line-height: 1;
  }
  .chip-x:hover {
    color: var(--danger);
  }
  .tag-input {
    width: 90px;
    height: 24px;
    border: 1px dashed var(--border-strong);
    border-radius: 999px;
    background: transparent;
    padding: 0 10px;
    font-size: 12.5px;
    outline: none;
  }
  .tag-input:focus {
    border-style: solid;
    border-color: var(--accent);
    width: 140px;
  }
  .related {
    margin-top: 14px;
  }
  .label-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
  }
  .state {
    font-size: 12px;
    color: var(--ai);
  }
  .note {
    margin: 2px 0 4px;
    font-size: 13px;
    color: var(--muted);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .note.err {
    color: var(--danger);
  }
  .note.warn {
    color: var(--warn);
  }
  .rel {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 6px 4px 6px 0;
    border-radius: 8px;
  }
  .rel + .rel {
    border-top: 1px solid var(--border);
  }
  .rel-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
    text-align: left;
    border: 0;
    background: none;
    padding: 2px 6px;
    border-radius: 6px;
  }
  .rel-main:hover {
    background: var(--accent-soft);
  }
  .rel-title {
    font-weight: 600;
    color: var(--accent-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rel-reason {
    font-size: 12.5px;
    color: var(--text-2);
  }
  .rel-date {
    font-size: 12px;
    color: var(--faint);
    white-space: nowrap;
    padding-top: 4px;
  }
  .rel-hide {
    border: 0;
    background: none;
    color: var(--faint);
    font-size: 16px;
    line-height: 1;
    padding: 4px;
    border-radius: 5px;
  }
  .rel-hide:hover {
    color: var(--text);
    background: var(--surface-3);
  }
</style>
