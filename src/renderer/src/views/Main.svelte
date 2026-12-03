<script lang="ts">
  import { onMount, tick } from 'svelte';
  import type { AiStatus, Draft, MemoDetail, MemoSummary, SearchHit, Settings, TagInfo } from '@shared/types.ts';
  import Help from '../components/Help.svelte';
  import MemoEditor from '../components/MemoEditor.svelte';
  import SettingsSheet from '../components/Settings.svelte';
  import Snippet from '../components/Snippet.svelte';
  import { errorMessage, isMac, isWeb, onCoreEvent, onSignal, rpc, shell } from '../lib/bridge.ts';
  import { displayTitle, firstLine, fullDate, shortDate } from '../lib/format.ts';
  import { composing, formatAccelerator, mod } from '../lib/keys.ts';

  type Filter = { kind: 'all' } | { kind: 'sticky' } | { kind: 'drafts' } | { kind: 'tag'; id: number; name: string };
  type Toast = { id: number; text: string; action?: { label: string; run: () => void } };

  let filter = $state<Filter>({ kind: 'all' });
  let query = $state('');
  let items = $state<MemoSummary[]>([]);
  let total = $state(0);
  let allCount = $state<number | null>(null);
  let stickyCount = $state(0);
  let hits = $state<SearchHit[]>([]);
  let drafts = $state<Draft[]>([]);
  let tags = $state<TagInfo[]>([]);
  let selectedId = $state<number | null>(null);
  let selectedDraft = $state<string | null>(null);
  let detail = $state<MemoDetail | null>(null);
  let highlight = $state<string | null>(null);
  let settings = $state<Settings | null>(null);
  let ai = $state<AiStatus | null>(null);
  let panel = $state<null | 'settings' | 'help'>(null);
  let toast = $state<Toast | null>(null);
  let editor = $state<MemoEditor>();
  let searchInput = $state<HTMLInputElement>();
  let listEl = $state<HTMLDivElement>();

  let listSeq = 0;
  let refreshTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingIds: Set<number> | null = new Set();
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  const searching = $derived(filter.kind !== 'drafts' && query.trim().length > 0);
  const rowIds = $derived(searching ? hits.map((h) => h.id) : items.map((m) => m.id));
  const modKey = isMac ? '⌘' : 'Ctrl';
  const currentDraft = $derived(drafts.find((d) => d.id === selectedDraft) ?? null);

  /** 제목이 없고 조각이 본문 첫머리부터면 조각만 보여 준다(같은 글이 두 번 나오지 않게). */
  function leadOf(h: SearchHit): string | null {
    return h.title ?? (h.segments[0]?.t === '…' ? h.firstLine : null);
  }

  function showToast(text: string, action?: Toast['action']) {
    toast = { id: Date.now(), text, action };
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), action ? 7000 : 4000);
  }

  async function loadList() {
    const my = ++listSeq;
    const tagId = filter.kind === 'tag' ? filter.id : null;
    const sticky = filter.kind === 'sticky';
    try {
      if (filter.kind === 'drafts') {
        drafts = await rpc('draft.list', {});
        if (!drafts.some((d) => d.id === selectedDraft)) selectedDraft = drafts[0]?.id ?? null;
        return;
      }
      if (searching) {
        const r = await rpc('search', { query, tagId, sticky, limit: 100 });
        if (my !== listSeq) return;
        hits = r;
      } else {
        const r = await rpc('memo.list', { tagId, sticky, limit: 300 });
        if (my !== listSeq) return;
        items = r.items;
        total = r.total;
      }
      if (selectedId == null && rowIds.length) void select(rowIds[0]);
    } catch (e) {
      showToast(errorMessage(e));
    }
  }

  async function loadMeta() {
    try {
      const [all, st, t, d] = await Promise.all([
        rpc('memo.list', { limit: 1 }),
        rpc('memo.list', { sticky: true, limit: 1 }),
        rpc('tag.list', {}),
        rpc('draft.list', {}),
      ]);
      allCount = all.total;
      stickyCount = st.total;
      tags = t;
      if (filter.kind !== 'drafts') drafts = d;
      if (filter.kind === 'tag' && !t.some((x) => x.id === (filter as { id: number }).id)) setFilter({ kind: 'all' });
    } catch {
      /* 다음 이벤트 때 다시 */
    }
  }

  async function loadDetail(id: number) {
    try {
      const d = await rpc('memo.get', { id });
      if (selectedId !== id) return;
      detail = d;
      if (!d) selectedId = null;
    } catch (e) {
      showToast(errorMessage(e));
    }
  }

  async function select(id: number, opts: { highlight?: string | null } = {}) {
    if (id !== selectedId) await editor?.flush();
    highlight = null;
    selectedId = id;
    await loadDetail(id);
    // 새 메모 본문이 들어온 뒤에 강조해야 이전 메모 본문에서 찾지 않는다.
    if (selectedId === id) highlight = opts.highlight ?? null;
    await tick();
    listEl?.querySelector<HTMLElement>(`[data-id="${id}"]`)?.scrollIntoView({ block: 'nearest' });
  }

  function setFilter(f: Filter) {
    filter = f;
    if (f.kind === 'drafts') query = '';
    void loadList();
  }

  function scheduleRefresh(ids?: number[]) {
    if (ids && pendingIds) for (const id of ids) pendingIds.add(id);
    else pendingIds = null;
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => {
      const touched = pendingIds;
      pendingIds = new Set();
      void loadList();
      void loadMeta();
      if (selectedId != null && (!touched || touched.has(selectedId))) void loadDetail(selectedId);
    }, 100);
  }

  let searchTimer: ReturnType<typeof setTimeout> | null = null;
  function onSearchInput() {
    if (searchTimer) clearTimeout(searchTimer);
    searchTimer = setTimeout(() => void loadList(), 60);
  }

  function onSearchKey(e: KeyboardEvent) {
    if (composing(e)) return;
    if (e.key === 'Escape' && query) {
      e.preventDefault();
      query = '';
      void loadList();
    } else if (e.key === 'ArrowDown' || e.key === 'Enter') {
      e.preventDefault();
      if (rowIds.length) {
        void select(selectedId != null && rowIds.includes(selectedId) ? selectedId : rowIds[0], { highlight: query.trim() || null });
        listEl?.focus();
      }
    }
  }

  function onListKey(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    if (filter.kind === 'drafts') {
      const ids = drafts.map((d) => d.id);
      const i = ids.indexOf(selectedDraft ?? '');
      selectedDraft = ids[Math.min(ids.length - 1, Math.max(0, i + (e.key === 'ArrowDown' ? 1 : -1)))] ?? null;
      return;
    }
    const i = selectedId == null ? -1 : rowIds.indexOf(selectedId);
    const next = rowIds[Math.min(rowIds.length - 1, Math.max(0, i + (e.key === 'ArrowDown' ? 1 : -1)))];
    if (next != null) void select(next, { highlight: searching ? query.trim() : null });
  }

  async function remove(id: number) {
    await editor?.flush();
    const idx = rowIds.indexOf(id);
    try {
      await rpc('memo.delete', { id });
    } catch (e) {
      showToast(errorMessage(e));
      return;
    }
    const next = rowIds[idx + 1] ?? rowIds[idx - 1] ?? null;
    selectedId = null;
    detail = null;
    if (next != null && next !== id) void select(next);
    showToast('메모를 삭제했어요.', {
      label: '되돌리기',
      run: async () => {
        try {
          await rpc('memo.restore', { id });
          void select(id);
        } catch (e) {
          showToast(errorMessage(e));
        }
      },
    });
  }

  async function deleteDraft(id: string) {
    const d = drafts.find((x) => x.id === id);
    await rpc('draft.delete', { id });
    if (d) {
      showToast('초안을 지웠어요.', {
        label: '되돌리기',
        run: () => void rpc('draft.save', { id: d.id, body: d.body }),
      });
    }
  }

  function aiLabel(s: AiStatus | null): string {
    if (!s || s.state === 'off') return 'AI 꺼짐';
    if (s.state === 'needs-setup') return 'AI 모델 선택 필요';
    if (s.state === 'offline') return `AI 연결 끊김${s.pending ? ` · 대기 ${s.pending}` : ''}`;
    if (s.state === 'working' || s.pending) return `AI 분석 중 · 대기 ${s.pending}`;
    if (s.failed) return `AI 실패 ${s.failed}`;
    return 'AI 연결됨';
  }

  function onKeydown(e: KeyboardEvent) {
    if (panel) return;
    if (mod(e) && e.code === 'KeyF') {
      e.preventDefault();
      if (filter.kind === 'drafts') setFilter({ kind: 'all' });
      searchInput?.focus();
      searchInput?.select();
    } else if (mod(e) && e.code === 'KeyN') {
      e.preventDefault();
      void shell('openCapture', {});
    }
  }

  onMount(() => {
    void rpc('settings.get', {}).then((s) => (settings = s));
    void rpc('ai.status', {}).then((s) => (ai = s));
    void loadList();
    void loadMeta();
    const offEvent = onCoreEvent((e) => {
      if (e.type === 'memos-changed') scheduleRefresh(e.ids);
      else if (e.type === 'memo-ai-updated' && e.id === selectedId) void loadDetail(e.id);
      else if (e.type === 'drafts-changed') {
        if (filter.kind === 'drafts') void loadList();
        void loadMeta();
      } else if (e.type === 'ai-status') ai = e.status;
      else if (e.type === 'settings-changed') settings = e.settings;
    });
    const offSignal = onSignal((s) => {
      if (s.type !== 'main-open') return;
      if (s.view === 'settings' || s.view === 'help') panel = s.view;
      else if (s.view === 'drafts') {
        panel = null;
        setFilter({ kind: 'drafts' });
      }
      if (s.memoId != null) {
        panel = null;
        if (filter.kind !== 'all') filter = { kind: 'all' };
        query = s.query ?? '';
        void loadList();
        void select(s.memoId, { highlight: s.query ?? null });
      }
    });
    return () => {
      offEvent();
      offSignal();
    };
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="app">
  <nav class="sidebar">
    <button class="btn primary new" onclick={() => void shell('openCapture', {})} data-testid="new-memo">
      <span>새 메모</span>
      {#if settings && !isWeb}<span class="acc">{formatAccelerator(settings.shortcuts.capture, isMac)}</span>{/if}
    </button>
    <button class="nav" class:on={filter.kind === 'all'} onclick={() => setFilter({ kind: 'all' })}>
      <span>모든 메모</span><span class="n">{allCount ?? ''}</span>
    </button>
    <button class="nav" class:on={filter.kind === 'sticky'} onclick={() => setFilter({ kind: 'sticky' })} data-testid="nav-stickies">
      <span>스티커 메모</span><span class="n">{stickyCount || ''}</span>
    </button>
    <button class="nav" class:on={filter.kind === 'drafts'} onclick={() => setFilter({ kind: 'drafts' })} data-testid="nav-drafts">
      <span>초안</span><span class="n">{drafts.length || ''}</span>
    </button>

    {#if tags.length}
      <div class="group">태그</div>
      <div class="tags">
        {#each tags as t (t.id)}
          <button
            class="nav tag"
            class:on={filter.kind === 'tag' && filter.id === t.id}
            onclick={() => setFilter({ kind: 'tag', id: t.id, name: t.name })}
          >
            <span class="tname">#{t.name}</span><span class="n">{t.count}</span>
          </button>
        {/each}
      </div>
    {:else}
      <div class="grow"></div>
    {/if}

    <div class="bottom">
      <button class="ai-chip {ai?.state ?? 'off'}" onclick={() => (panel = 'settings')} title={ai?.lastError ?? ''} data-testid="ai-chip">
        <span class="dot"></span>{aiLabel(ai)}
      </button>
      <div class="links">
        <button class="btn small ghost" onclick={() => (panel = 'settings')} data-testid="open-settings">설정</button>
        <button class="btn small ghost" onclick={() => (panel = 'help')}>도움말</button>
      </div>
    </div>
  </nav>

  <section class="listcol">
    {#if filter.kind === 'drafts'}
      <div class="listhead"><h2>초안</h2><span class="muted small">쓰다 닫은 메모</span></div>
      <div class="list" bind:this={listEl} tabindex="-1" onkeydown={onListKey} role="listbox" aria-label="초안">
        {#each drafts as d (d.id)}
          <button class="item" class:sel={d.id === selectedDraft} onclick={() => (selectedDraft = d.id)} role="option" aria-selected={d.id === selectedDraft}>
            <div class="row"><span class="title">{firstLine(d.body, 60) || '(빈 줄)'}</span><span class="date">{shortDate(d.updatedAt)}</span></div>
          </button>
        {:else}
          <p class="empty">초안이 없어요.<br />입력창을 저장하지 않고 닫으면 여기에 남아요.</p>
        {/each}
      </div>
    {:else}
      <div class="listhead">
        <div class="searchbox">
          <input
            bind:this={searchInput}
            bind:value={query}
            oninput={onSearchInput}
            onkeydown={onSearchKey}
            placeholder={`본문 검색 (${modKey}+F)`}
            spellcheck="false"
            aria-label="본문 검색"
            data-testid="main-search"
          />
          {#if query}<button class="clear" onclick={() => { query = ''; void loadList(); }} aria-label="검색어 지우기">×</button>{/if}
        </div>
        {#if filter.kind === 'sticky'}
          <div class="sticky-head">
            <span class="muted small">바탕화면에 붙여 두는 메모</span>
            <button class="btn small" onclick={() => void shell('newSticky', {})} data-testid="new-sticky">+ 새 스티커</button>
          </div>
        {/if}
        {#if filter.kind === 'tag'}
          <div class="filter-chip">
            <span>#{filter.name}</span>
            <button onclick={() => setFilter({ kind: 'all' })} aria-label="태그 필터 해제">×</button>
          </div>
        {/if}
      </div>
      <div class="list" bind:this={listEl} tabindex="-1" onkeydown={onListKey} role="listbox" aria-label="메모 목록" data-testid="memo-list">
        {#if searching}
          {#each hits as h (h.id)}
            <button class="item" class:sel={h.id === selectedId} data-id={h.id} onclick={() => void select(h.id, { highlight: query.trim() })} role="option" aria-selected={h.id === selectedId}>
              <div class="row">
                {#if leadOf(h)}<span class="title">{leadOf(h)}</span>{:else}<span class="text lead"><Snippet segments={h.segments} /></span>{/if}
                <span class="date">{shortDate(h.createdAt)}</span>
              </div>
              {#if leadOf(h)}<div class="text"><Snippet segments={h.segments} /></div>{/if}
            </button>
          {:else}
            <p class="empty">‘{query.trim()}’이(가) 들어간 메모가 없어요.</p>
          {/each}
        {:else}
          {#each items as m (m.id)}
            <button class="item" class:sel={m.id === selectedId} data-id={m.id} onclick={() => void select(m.id)} role="option" aria-selected={m.id === selectedId}>
              <div class="row">
                {#if m.sticky}<span class="note-dot" data-note={m.sticky.color} title={m.sticky.open ? '바탕화면에 붙어 있는 스티커 메모' : '스티커 메모(닫힘)'}></span>{/if}
                <span class="title">{displayTitle(m)}</span>
                <span class="date">{shortDate(m.updatedAt)}</span>
              </div>
              {#if m.title}<div class="text">{m.preview}</div>{/if}
              {#if m.tags.length || m.relatedCount || m.ai === 'pending' || m.ai === 'running' || m.ai === 'failed'}
                <div class="badges">
                  {#each m.tags.slice(0, 3) as t (t.id)}<span class="tg">#{t.name}</span>{/each}
                  {#if m.relatedCount}<span class="rc" title="관련 메모">↔ {m.relatedCount}</span>{/if}
                  {#if m.ai === 'pending' || m.ai === 'running'}<span class="ai-wait" title="AI가 아직 분석하지 않았어요">분석 대기</span>{/if}
                  {#if m.ai === 'failed'}<span class="ai-fail" title="AI 처리 실패">AI 실패</span>{/if}
                </div>
              {/if}
            </button>
          {:else}
            {#if filter.kind === 'sticky'}
              <p class="empty">스티커 메모가 없어요.<br />‘+ 새 스티커’를 누르거나, 메모를 열고 ‘스티커로 띄우기’를 누르세요.</p>
            {:else if allCount !== null}<p class="empty">아직 메모가 없어요.</p>{/if}
          {/each}
        {/if}
      </div>
      <div class="listfoot">{searching ? `${hits.length >= 100 ? '100+' : hits.length}개 찾음` : `${total}개`}</div>
    {/if}
  </section>

  <main class="detail">
    {#if filter.kind === 'drafts'}
      {#if currentDraft}
        <div class="draft-view">
          <div class="draft-head">
            <div>
              <h2>초안</h2>
              <div class="muted small">마지막 입력 {fullDate(currentDraft.updatedAt)}</div>
            </div>
            <div class="actions">
              <button class="btn primary" onclick={() => void shell('openCapture', { draftId: currentDraft.id })}>이어 쓰기</button>
              <button class="btn danger" onclick={() => void deleteDraft(currentDraft.id)}>지우기</button>
            </div>
          </div>
          <pre class="draft-body">{currentDraft.body}</pre>
        </div>
      {:else}
        <div class="welcome"><p class="muted">고를 초안이 없어요.</p></div>
      {/if}
    {:else if detail}
      <MemoEditor
        bind:this={editor}
        {detail}
        {highlight}
        {ai}
        onopen={(id) => void select(id)}
        ondelete={(id) => void remove(id)}
        onhighlightdone={() => (highlight = null)}
        onerror={(m) => showToast(m)}
      />
    {:else if allCount === 0}
      <div class="welcome">
        <h1>일단 적어.</h1>
        <p>나중에 몇 글자면 찾아요.</p>
        <ul>
          {#if settings}
            <li><kbd>{formatAccelerator(settings.shortcuts.capture, isMac)}</kbd> 어디서든 새 메모</li>
            <li><kbd>{formatAccelerator(settings.shortcuts.search, isMac)}</kbd> 어디서든 검색</li>
          {/if}
          <li><kbd>{modKey}</kbd>+<kbd>Enter</kbd> 저장하고 닫기</li>
        </ul>
        <button class="btn primary" onclick={() => void shell('openCapture', {})}>첫 메모 쓰기</button>
        <button class="btn ghost" onclick={() => (panel = 'help')}>시작 안내 보기</button>
      </div>
    {:else}
      <div class="welcome"><p class="muted">왼쪽에서 메모를 고르세요.</p></div>
    {/if}
  </main>
</div>

{#if panel === 'settings' && settings}
  <SettingsSheet {settings} {ai} onclose={() => (panel = null)} ontoast={(t) => showToast(t)} />
{:else if panel === 'help' && settings}
  <Help {settings} onclose={() => (panel = null)} onsettings={() => (panel = 'settings')} />
{/if}

{#if toast}
  {#key toast.id}
    <div class="toast" role="status">
      <span>{toast.text}</span>
      {#if toast.action}
        <button
          class="btn small"
          onclick={() => {
            toast?.action?.run();
            toast = null;
          }}>{toast.action.label}</button
        >
      {/if}
    </div>
  {/key}
{/if}

<style>
  .app {
    display: grid;
    grid-template-columns: 208px minmax(250px, 340px) minmax(0, 1fr);
    height: 100%;
  }
  .sidebar {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 14px 10px 10px;
    background: var(--bg);
    border-right: 1px solid var(--border);
    min-height: 0;
  }
  .new {
    justify-content: space-between;
    height: 36px;
    margin-bottom: 12px;
  }
  .acc {
    font-size: 11px;
    opacity: 0.8;
  }
  .nav {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    text-align: left;
    color: var(--text-2);
  }
  .nav:hover {
    background: var(--surface-2);
  }
  .nav.on {
    background: var(--surface-3);
    color: var(--text);
    font-weight: 600;
  }
  .n {
    font-size: 12px;
    color: var(--faint);
    font-weight: 400;
  }
  .group {
    margin: 16px 10px 4px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--faint);
  }
  .tags {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
  }
  .grow {
    flex: 1;
  }
  .tag {
    height: 29px;
  }
  .tname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bottom {
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }
  .ai-chip {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    padding: 6px 10px;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    font-size: 12.5px;
    color: var(--muted);
    text-align: left;
  }
  .ai-chip:hover {
    background: var(--surface-2);
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--faint);
  }
  .ai-chip.idle .dot {
    background: var(--ok);
  }
  .ai-chip.working .dot {
    background: var(--ai);
  }
  .ai-chip.offline .dot,
  .ai-chip.needs-setup .dot {
    background: var(--warn);
  }
  .links {
    display: flex;
    gap: 2px;
    margin-top: 2px;
  }

  .listcol {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: color-mix(in srgb, var(--bg) 60%, var(--surface));
    border-right: 1px solid var(--border);
  }
  .listhead {
    padding: 12px 12px 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .listhead h2 {
    margin: 4px 4px 0;
    font-size: 16px;
  }
  .searchbox {
    position: relative;
  }
  .searchbox input {
    width: 100%;
    height: 36px;
    padding: 0 30px 0 12px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-strong);
    background: var(--surface);
    outline: none;
  }
  .searchbox input:focus {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 18%, transparent);
  }
  .clear {
    position: absolute;
    right: 4px;
    top: 5px;
    width: 26px;
    height: 26px;
    border: 0;
    background: none;
    color: var(--faint);
    font-size: 17px;
  }
  .sticky-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 0 2px;
  }
  .row .note-dot {
    align-self: center;
  }
  .filter-chip {
    align-self: flex-start;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 2px 4px 2px 10px;
    border-radius: 999px;
    background: var(--ai-soft);
    color: var(--ai);
    font-size: 12.5px;
  }
  .filter-chip button {
    border: 0;
    background: none;
    color: inherit;
    font-size: 15px;
    line-height: 1;
  }
  .list {
    flex: 1;
    overflow-y: auto;
    padding: 0 8px 8px;
    outline: none;
  }
  .item {
    display: block;
    width: 100%;
    text-align: left;
    padding: 9px 10px 10px;
    margin-bottom: 2px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: none;
  }
  .item:hover {
    background: var(--surface-2);
  }
  .item.sel {
    background: var(--surface);
    border-color: var(--border-strong);
    box-shadow: 0 1px 2px rgb(0 0 0 / 5%);
  }
  .row {
    display: flex;
    align-items: baseline;
    gap: 8px;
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
    font-size: 11.5px;
    color: var(--faint);
    white-space: nowrap;
  }
  .text {
    margin-top: 2px;
    font-size: 13px;
    color: var(--muted);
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
    color: var(--text);
    font-size: 13.5px;
  }
  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 4px;
    font-size: 11.5px;
  }
  .tg {
    color: var(--ai);
  }
  .rc {
    color: var(--accent-text);
  }
  .ai-wait {
    color: var(--faint);
  }
  .ai-fail {
    color: var(--danger);
  }
  .empty {
    margin: 30px 12px;
    text-align: center;
    color: var(--muted);
    font-size: 13px;
    line-height: 1.7;
  }
  .listfoot {
    padding: 6px 16px 8px;
    font-size: 11.5px;
    color: var(--faint);
    border-top: 1px solid var(--border);
  }
  .small {
    font-size: 12px;
  }

  .detail {
    min-width: 0;
    min-height: 0;
    background: var(--surface);
  }
  .welcome {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 24px;
    text-align: center;
  }
  .welcome h1 {
    margin: 0;
    font-size: 30px;
  }
  .welcome p {
    margin: 0 0 8px;
    color: var(--muted);
  }
  .welcome ul {
    list-style: none;
    padding: 0;
    margin: 10px 0 18px;
    color: var(--text-2);
    line-height: 2.1;
  }
  .draft-view {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .draft-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px;
    padding: 18px 22px 10px;
    border-bottom: 1px solid var(--border);
  }
  .draft-head h2 {
    margin: 0;
    font-size: 18px;
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .draft-body {
    flex: 1;
    margin: 0;
    padding: 16px 22px;
    overflow: auto;
    white-space: pre-wrap;
    font-family: var(--font);
    font-size: 15.5px;
    line-height: 1.7;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 22px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 12px;
    max-width: min(560px, calc(100% - 40px));
    padding: 10px 12px 10px 16px;
    border-radius: var(--radius);
    background: var(--text);
    color: var(--bg);
    box-shadow: var(--shadow);
    font-size: 13.5px;
    z-index: 30;
    animation: rise 0.16s ease-out;
  }
  .toast .btn {
    background: transparent;
    color: var(--bg);
    border-color: color-mix(in srgb, var(--bg) 40%, transparent);
  }
  @keyframes rise {
    from {
      opacity: 0;
      transform: translate(-50%, 6px);
    }
  }
</style>
