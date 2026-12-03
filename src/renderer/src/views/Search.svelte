<script lang="ts">
  import { onMount, tick } from 'svelte';
  import type { MemoSummary, SearchHit } from '@shared/types.ts';
  import Snippet from '../components/Snippet.svelte';
  import { errorMessage, isMac, onCoreEvent, onSignal, rpc, shell } from '../lib/bridge.ts';
  import { displayTitle, shortDate } from '../lib/format.ts';
  import { composing, mod } from '../lib/keys.ts';

  let query = $state('');
  let hits = $state<SearchHit[]>([]);
  let recent = $state<MemoSummary[]>([]);
  let total = $state(0);
  let selected = $state(0);
  let error = $state('');
  let searched = $state('');
  let input: HTMLInputElement;
  let listEl: HTMLDivElement;

  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const showingRecent = $derived(!query.trim());
  const count = $derived(showingRecent ? recent.length : hits.length);
  const modKey = isMac ? '⌘' : 'Ctrl';

  /** 제목이 없고 조각이 본문 첫머리부터면 조각만 보여 준다(같은 글이 두 번 나오지 않게). */
  function leadLine(h: SearchHit): string | null {
    if (h.title) return h.title;
    return h.segments[0]?.t === '…' ? h.firstLine : null;
  }

  async function run(q: string) {
    const my = ++seq;
    try {
      if (!q.trim()) {
        const r = await rpc('memo.list', { limit: 12 });
        if (my !== seq) return;
        recent = r.items;
        total = r.total;
        hits = [];
      } else {
        const r = await rpc('search', { query: q, limit: 50 });
        if (my !== seq) return;
        hits = r;
      }
      searched = q;
      error = '';
      if (selected >= count) selected = Math.max(0, count - 1);
    } catch (e) {
      if (my === seq) error = errorMessage(e);
    }
  }

  // 입력하는 동안(한글 조합 중 포함) 결과를 바로 갱신한다.
  function onInput() {
    selected = 0;
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => void run(query), 50);
  }

  async function move(delta: number) {
    if (!count) return;
    selected = (selected + delta + count) % count;
    await tick();
    listEl?.querySelector<HTMLElement>(`[data-index="${selected}"]`)?.scrollIntoView({ block: 'nearest' });
  }

  async function open(index = selected) {
    const id = showingRecent ? recent[index]?.id : hits[index]?.id;
    if (id == null) return;
    await shell('openMain', { memoId: id, query: showingRecent ? null : query.trim() });
  }

  function onKeydown(e: KeyboardEvent) {
    if (composing(e)) return; // 조합 중 Enter·방향키는 글자 확정용
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      void move(1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      void move(-1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      void open();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      void shell('hide', {});
    } else if (mod(e) && e.code === 'KeyN') {
      e.preventDefault();
      void shell('hide', {}).then(() => shell('openCapture', {}));
    }
  }

  onMount(() => {
    void run('');
    input.focus();
    const offSignal = onSignal((s) => {
      if (s.type === 'search-open') {
        void run(query);
        void tick().then(() => {
          input.focus();
          input.select();
        });
      }
    });
    // 메모를 고치거나 지우면 결과에 바로 반영한다.
    const offEvent = onCoreEvent((e) => {
      if (e.type === 'memos-changed' || e.type === 'memo-ai-updated') void run(query);
    });
    const onFocus = () => input?.focus();
    window.addEventListener('focus', onFocus);
    return () => {
      offSignal();
      offEvent();
      window.removeEventListener('focus', onFocus);
    };
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="palette">
  <!-- 테두리 없는 창: 머리띠를 끌어 옮긴다(단추·입력란은 제외). -->
  <header class="bar" data-tauri-drag-region="deep">
    <svg class="glass" viewBox="0 0 20 20" aria-hidden="true"
      ><circle cx="8.5" cy="8.5" r="5.5" fill="none" stroke="currentColor" stroke-width="2" /><path
        d="m13 13 4.5 4.5"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
      /></svg
    >
    <input
      bind:this={input}
      bind:value={query}
      oninput={onInput}
      placeholder="기억나는 글자 몇 개"
      spellcheck="false"
      autocomplete="off"
      aria-label="메모 검색"
      data-testid="search-input"
    />
    <span class="count">
      {#if showingRecent}메모 {total}개{:else if searched === query}{hits.length >= 50 ? '50개+' : `${hits.length}개`}{/if}
    </span>
  </header>

  <div class="list" bind:this={listEl} role="listbox" aria-label="검색 결과">
    {#if error}
      <p class="empty error">{error}</p>
    {:else if showingRecent}
      {#if recent.length}
        <div class="section">최근 메모</div>
        {#each recent as m, i (m.id)}
          <button
            class="item"
            class:sel={i === selected}
            data-index={i}
            role="option"
            aria-selected={i === selected}
            onmousemove={() => (selected = i)}
            onclick={() => void open(i)}
          >
            <div class="row">
              <span class="title">{displayTitle(m)}</span>
              <span class="date">{shortDate(m.createdAt)}</span>
            </div>
            {#if m.title}<div class="text">{m.preview}</div>{/if}
          </button>
        {/each}
      {:else}
        <p class="empty">아직 메모가 없어요. <kbd>{modKey}</kbd>+<kbd>N</kbd> 으로 첫 메모를 적어 보세요.</p>
      {/if}
    {:else if hits.length}
      {#each hits as h, i (h.id)}
        <button
          class="item"
          class:sel={i === selected}
          data-index={i}
          role="option"
          aria-selected={i === selected}
          onmousemove={() => (selected = i)}
          onclick={() => void open(i)}
          data-testid="search-hit"
        >
          <div class="row">
            {#if leadLine(h)}
              <span class="title">{leadLine(h)}</span>
            {:else}
              <span class="text lead"><Snippet segments={h.segments} /></span>
            {/if}
            <span class="date" title="작성일">{shortDate(h.createdAt)}</span>
          </div>
          {#if leadLine(h)}<div class="text"><Snippet segments={h.segments} /></div>{/if}
          {#if h.tags.length}
            <div class="tags">{#each h.tags as t (t.id)}<span>#{t.name}</span>{/each}</div>
          {/if}
        </button>
      {/each}
    {:else if searched === query}
      <p class="empty">‘{query.trim()}’이(가) 들어간 메모가 없어요.</p>
    {/if}
  </div>

  <footer class="foot">
    <span><kbd>↑</kbd><kbd>↓</kbd> 고르기</span>
    <span><kbd>Enter</kbd> 열기</span>
    <span><kbd>{modKey}</kbd>+<kbd>N</kbd> 새 메모</span>
    <span><kbd>Esc</kbd> 닫기</span>
  </footer>
</div>

<style>
  .palette {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--surface);
    border: 1px solid var(--border-strong);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 16px;
    height: 58px;
    border-bottom: 1px solid var(--border);
  }
  .glass {
    width: 20px;
    height: 20px;
    color: var(--muted);
    flex: none;
  }
  input {
    flex: 1;
    height: 40px;
    border: 0;
    outline: none;
    background: transparent;
    font-size: 19px;
  }
  input::placeholder {
    color: var(--faint);
  }
  .count {
    font-size: 12px;
    color: var(--faint);
    white-space: nowrap;
  }
  .list {
    flex: 1;
    overflow-y: auto;
    padding: 6px;
  }
  .section {
    padding: 6px 10px 4px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--faint);
  }
  .item {
    display: block;
    width: 100%;
    text-align: left;
    padding: 9px 12px 10px;
    border: 0;
    border-radius: 8px;
    background: none;
  }
  .item.sel {
    background: var(--accent-soft);
  }
  .row {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .title {
    flex: 1;
    min-width: 0;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .date {
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
  }
  .text {
    margin-top: 2px;
    font-size: 13.5px;
    color: var(--text-2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .text.lead {
    flex: 1;
    min-width: 0;
    margin-top: 0;
    font-size: 14px;
    color: var(--text);
  }
  .tags {
    margin-top: 4px;
    display: flex;
    gap: 8px;
    font-size: 12px;
    color: var(--ai);
  }
  .empty {
    margin: 28px 16px;
    text-align: center;
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
  .foot {
    display: flex;
    gap: 16px;
    padding: 9px 16px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--muted);
  }
</style>
