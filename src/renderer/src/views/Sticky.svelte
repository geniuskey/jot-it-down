<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import type { StickyColor } from '@shared/types.ts';
  import { ApiError, errorMessage, isMac, isWeb, onCoreEvent, onSignal, params, rpc, shell } from '../lib/bridge.ts';
  import { composing, mod } from '../lib/keys.ts';
  import { isExternalUrl, renderMarkdown, sourceOffsetAt, toggleTask } from '../lib/markdown.ts';
  import { handleListEnter } from '../lib/mdedit.ts';
  import { STICKY_COLORS, isStickyColor } from '../lib/sticky.ts';

  // 스티커 메모 창 하나 = 메모 하나. 새 스티커는 처음 글을 적을 때 메모가 생긴다(빈 메모는 저장하지 않는다).
  const initialMemo = Number(params.get('memo')) || null;
  let memoId = $state<number | null>(initialMemo);
  const initial = params.get('color');
  let color = $state<StickyColor>(isStickyColor(initial) ? initial : 'yellow');
  let onTop = $state(false);
  let body = $state('');
  /** 새 스티커는 바로 적고, 있던 스티커는 Markdown 으로 보여 준다. */
  let editing = $state(initialMemo == null);
  let menu = $state<null | 'menu' | 'delete'>(null);
  let active = $state(true);
  let notice = $state('');
  let error = $state('');
  let textarea = $state<HTMLTextAreaElement>();
  let viewEl = $state<HTMLDivElement>();

  let dirty = false;
  let closing = false;
  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let chain: Promise<unknown> = Promise.resolve();

  const html = $derived(renderMarkdown(body));
  const modKey = isMac ? '⌘' : 'Ctrl';

  async function load() {
    if (memoId == null) return;
    try {
      const d = await rpc('memo.get', { id: memoId });
      if (!d) {
        // 그새 지운 메모: 창을 닫는다.
        void shell('stickyClose', {});
        return;
      }
      if (!dirty && !(editing && document.activeElement === textarea)) body = d.memo.body;
      if (d.memo.sticky) {
        color = d.memo.sticky.color;
        onTop = d.memo.sticky.onTop;
      }
    } catch (e) {
      error = errorMessage(e);
    }
  }

  function onInput() {
    dirty = true;
    notice = '';
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => void flush(), 600);
  }

  /** 적은 글을 저장한다. 처음이면 메모를 만든다. 차례대로 하나씩. */
  function flush(): Promise<unknown> {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    const run = async () => {
      if (!dirty) return;
      const text = body;
      if (!text.trim()) {
        if (memoId != null) notice = '비운 채 닫으면 이 메모를 지워요.';
        return;
      }
      try {
        if (memoId == null) {
          const m = await shell('stickyCreate', { body: text, color, onTop });
          memoId = m.id;
        } else {
          await rpc('memo.update', { id: memoId, body: text });
        }
        if (text === body) dirty = false;
        error = '';
      } catch (e) {
        error =
          e instanceof ApiError && e.code === 'NOT_FOUND'
            ? '이미 지운 메모예요.'
            : `저장하지 못했어요. 창을 닫기 전에 내용을 복사해 두세요. (${errorMessage(e)})`;
      }
    };
    chain = chain.then(run, run);
    return chain;
  }

  async function close() {
    if (closing) return;
    closing = true;
    await flush();
    if (error && dirty) {
      closing = false; // 저장하지 못한 글이 있으면 닫지 않는다.
      return;
    }
    // 다 지우고 닫으면 메모도 지운다(사용자가 비운 것이다).
    if (memoId != null && !body.trim()) await rpc('memo.delete', { id: memoId }).catch(() => {});
    await shell('stickyClose', {}).catch((e) => {
      closing = false;
      error = errorMessage(e);
    });
  }

  async function remove() {
    menu = null;
    if (saveTimer) clearTimeout(saveTimer);
    dirty = false;
    await chain;
    if (memoId != null) {
      try {
        await rpc('memo.delete', { id: memoId });
      } catch (e) {
        error = errorMessage(e);
        return;
      }
    }
    closing = true;
    await shell('stickyClose', {}).catch(() => {});
  }

  async function setColor(c: StickyColor) {
    color = c;
    if (memoId == null) return;
    await rpc('sticky.update', { memoId, color: c }).catch((e) => (error = errorMessage(e)));
  }

  async function toggleOnTop() {
    onTop = !onTop;
    await shell('stickyOnTop', { onTop }).catch((e) => {
      onTop = !onTop;
      error = errorMessage(e);
    });
  }

  async function openInMain() {
    menu = null;
    await flush();
    await shell('openMain', { memoId });
  }

  function newSticky() {
    menu = null;
    void shell('newSticky', { color });
  }

  /** 원문 고치기로 바꾸고 커서를 [start, end) 에 둔다. */
  async function edit(start = body.length, end = start) {
    editing = true;
    await tick();
    if (!textarea) return;
    textarea.focus();
    textarea.setSelectionRange(start, end);
  }

  function view() {
    void flush();
    if (body.trim()) editing = false;
  }

  function onViewClick(e: MouseEvent) {
    const target = e.target as HTMLElement;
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
      if (isExternalUrl(href)) void shell('openExternal', { url: href }).catch((err) => (error = errorMessage(err)));
      return;
    }
    if (window.getSelection()?.toString()) return;
    void edit(body.trim() ? sourceOffsetAt(body, e) : body.length);
  }

  function onBodyKey(e: KeyboardEvent) {
    if (handleListEnter(e, textarea!)) return;
    if (e.key === 'Escape' && !composing(e)) {
      e.preventDefault();
      if (menu) menu = null;
      else if (body.trim()) {
        view();
        void tick().then(() => viewEl?.focus());
      }
    }
  }

  function onBodyBlur() {
    void flush();
    // 창 안에서 다른 곳(머리띠·메뉴)을 누를 때는 그대로, 창이 뒤로 가면 보기로 돌아간다(onWindowBlur).
  }

  function onKeydown(e: KeyboardEvent) {
    if (composing(e)) return;
    if (mod(e) && e.code === 'KeyN') {
      e.preventDefault();
      newSticky();
    } else if (mod(e) && e.code === 'KeyD') {
      e.preventDefault();
      menu = 'delete';
    } else if (mod(e) && e.code === 'KeyW') {
      e.preventDefault();
      void close();
    } else if (mod(e) && e.code === 'KeyS') {
      e.preventDefault();
      void flush();
    } else if (mod(e) && e.code === 'KeyE') {
      e.preventDefault();
      if (editing) view();
      else void edit();
    } else if (e.key === 'Escape' && menu) {
      e.preventDefault();
      menu = null;
    }
  }

  function onViewKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && e.target === e.currentTarget) {
      e.preventDefault();
      void edit();
    }
  }

  function startResize(e: MouseEvent) {
    if (isWeb || e.button !== 0) return;
    e.preventDefault();
    void getCurrentWindow()
      .startResizeDragging('SouthEast')
      .catch(() => {});
  }

  onMount(() => {
    const ready = async () => {
      await load();
      await tick();
      await shell('stickyReady', {}).catch(() => {});
      if (editing) textarea?.focus();
    };
    void ready();
    const offEvent = onCoreEvent((e) => {
      if (e.type === 'memos-changed' && memoId != null && (!e.ids || e.ids.includes(memoId))) void load();
    });
    const offSignal = onSignal((s) => {
      if (s.type === 'sticky-close-requested') void close();
    });
    const onFocus = () => (active = true);
    const onBlur = () => {
      active = false;
      menu = menu === 'delete' ? menu : null;
      void flush();
      // 바탕화면에서는 적용된 모양으로 보인다(할 일 체크박스 등).
      if (body.trim()) editing = false;
    };
    const onUnload = () => void flush();
    window.addEventListener('focus', onFocus);
    window.addEventListener('blur', onBlur);
    window.addEventListener('beforeunload', onUnload);
    active = document.hasFocus();
    return () => {
      offEvent();
      offSignal();
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('beforeunload', onUnload);
    };
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="note" class:active data-note={color} data-testid="sticky">
  <!-- 테두리 없는 창: 머리띠를 끌어 옮긴다(단추는 제외). -->
  <header class="bar" data-tauri-drag-region="deep">
    <button class="icon" onclick={newSticky} title={`새 스티커 메모 (${modKey}+N)`} aria-label="새 스티커 메모" data-testid="sticky-new">
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3v10M3 8h10" /></svg>
    </button>
    <span class="grow"></span>
    <button
      class="icon"
      class:on={onTop}
      onclick={() => void toggleOnTop()}
      title={onTop ? '항상 위에 두기 끄기' : '항상 위에 두기'}
      aria-label="항상 위에 두기"
      aria-pressed={onTop}
      data-testid="sticky-ontop"
    >
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 2.5h4M7 2.5v4L4.5 9h7L9 6.5v-4M8 9v4.5" /></svg>
    </button>
    <button
      class="icon"
      class:on={menu != null}
      onclick={() => (menu = menu ? null : 'menu')}
      title="메뉴"
      aria-label="메뉴"
      aria-expanded={menu != null}
      data-testid="sticky-menu"
    >
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8h.01M8 8h.01M12.5 8h.01" class="dots" /></svg>
    </button>
    <button class="icon" onclick={() => void close()} title={`닫기 (${modKey}+W) · 메모는 남아요`} aria-label="닫기" data-testid="sticky-close">
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
    </button>
  </header>

  {#if menu === 'menu'}
    <div class="menu" role="menu" aria-label="스티커 메뉴">
      <div class="swatches" role="group" aria-label="색">
        {#each STICKY_COLORS as c (c.id)}
          <button
            class="swatch"
            class:on={c.id === color}
            data-note={c.id}
            onclick={() => void setColor(c.id)}
            title={c.name}
            aria-label={`${c.name}${c.id === color ? ' (지금 색)' : ''}`}
            data-testid={`sticky-color-${c.id}`}
          ></button>
        {/each}
      </div>
      <button class="item" role="menuitem" onclick={() => void openInMain()} disabled={memoId == null}>메모 목록에서 열기</button>
      <button class="item danger" role="menuitem" onclick={() => (menu = 'delete')} data-testid="sticky-delete">
        메모 삭제 <span class="acc">{modKey}+D</span>
      </button>
    </div>
  {:else if menu === 'delete'}
    <div class="menu confirm" role="alertdialog" aria-label="메모 삭제">
      <p>{memoId == null ? '이 스티커를 닫을까요?' : '이 메모를 지울까요? 목록과 검색에서도 사라져요.'}</p>
      <div class="row">
        <button class="btn small danger" onclick={() => void remove()} data-testid="sticky-delete-confirm">지우기</button>
        <button class="btn small ghost" onclick={() => (menu = null)}>취소</button>
      </div>
    </div>
  {/if}

  {#if !editing}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="md view"
      bind:this={viewEl}
      onclick={onViewClick}
      onkeydown={onViewKey}
      role="article"
      tabindex="-1"
      aria-label="스티커 메모 (누르면 고칠 수 있어요)"
      data-testid="sticky-view"
    >
      {#if body.trim()}
        {@html html}
      {:else}
        <p class="empty">눌러서 적으세요.</p>
      {/if}
    </div>
  {/if}
  <textarea
    class:hidden={!editing}
    bind:this={textarea}
    bind:value={body}
    oninput={onInput}
    onkeydown={onBodyKey}
    onblur={onBodyBlur}
    placeholder="적어 두세요…"
    spellcheck="false"
    aria-label="스티커 메모 본문 (Markdown)"
    data-testid="sticky-body"
  ></textarea>

  {#if error || notice}
    <div class="status" class:err={!!error} role="status">{error || notice}</div>
  {/if}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="grip" onmousedown={startResize} aria-hidden="true"></div>
</div>

<style>
  /* 스티커 위의 글은 스티커 색에 맞춘 색으로. 메뉴는 앱 기본 색 그대로 둔다. */
  .note > :not(.menu) {
    color: var(--text);
    --text: #23211c;
    --text-2: #45423b;
    --muted: #6f6a60;
    --faint: #8f8a7f;
    --surface-2: color-mix(in srgb, var(--note-bar) 70%, transparent);
    --border: color-mix(in srgb, #000 12%, transparent);
    --border-strong: color-mix(in srgb, #000 20%, transparent);
  }
  .note {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--note-bg);
    overflow: hidden;
  }
  .note[data-note='charcoal'] > :not(.menu) {
    --text: #efede8;
    --text-2: #d6d3cb;
    --muted: #aaa69d;
    --faint: #8a867e;
    --accent-text: #b3c0ff;
    --border: color-mix(in srgb, #fff 14%, transparent);
    --border-strong: color-mix(in srgb, #fff 22%, transparent);
  }
  @media (prefers-color-scheme: dark) {
    .note > :not(.menu) {
      --text: #ecebe7;
      --text-2: #cfccc4;
      --muted: #a29e95;
      --faint: #807c74;
      --border: color-mix(in srgb, #fff 12%, transparent);
      --border-strong: color-mix(in srgb, #fff 20%, transparent);
    }
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 32px;
    flex: none;
    padding: 0 4px;
    background: var(--note-bar);
    user-select: none;
  }
  .grow {
    flex: 1;
    align-self: stretch;
  }
  .icon {
    display: grid;
    place-content: center;
    width: 28px;
    height: 26px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-2);
    opacity: 0;
    transition: opacity 0.12s, background 0.12s;
  }
  /* 단추는 창을 쓰는 동안(포커스·마우스)만 보인다. 켜 둔 '항상 위'는 늘 보인다. */
  .note.active .icon,
  .note:hover .icon,
  .icon:focus-visible,
  .icon.on {
    opacity: 1;
  }
  .icon:hover,
  .icon.on {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }
  .icon svg {
    width: 16px;
    height: 16px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .icon svg .dots {
    stroke-width: 2.6;
  }
  .view {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 14px 18px;
    font-size: 14.5px;
    line-height: 1.6;
    cursor: text;
    outline: none;
  }
  .view .empty {
    color: var(--faint);
  }
  textarea {
    flex: 1;
    min-height: 0;
    width: 100%;
    resize: none;
    border: 0;
    outline: none;
    background: transparent;
    padding: 10px 14px 18px;
    font-size: 14.5px;
    line-height: 1.6;
    word-break: break-word;
  }
  textarea::placeholder {
    color: var(--faint);
  }
  textarea.hidden {
    display: none;
  }
  .menu {
    position: absolute;
    top: 34px;
    right: 6px;
    z-index: 3;
    width: min(240px, calc(100% - 12px));
    padding: 6px;
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow);
  }
  .swatches {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 4px;
    padding: 4px 2px 8px;
    border-bottom: 1px solid var(--border);
    margin-bottom: 4px;
  }
  .swatch {
    aspect-ratio: 1;
    border-radius: 6px;
    border: 1px solid color-mix(in srgb, #000 15%, transparent);
    background: var(--note-bg);
    padding: 0;
  }
  .swatch.on {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .item {
    display: flex;
    justify-content: space-between;
    align-items: center;
    width: 100%;
    padding: 7px 8px;
    border: 0;
    border-radius: 6px;
    background: none;
    text-align: left;
    font-size: 13px;
    color: var(--text);
  }
  .item:hover:not(:disabled) {
    background: var(--surface-2);
  }
  .item:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .item.danger {
    color: var(--danger);
  }
  .acc {
    font-size: 11.5px;
    color: var(--faint);
  }
  .confirm p {
    margin: 4px 6px 10px;
    font-size: 13px;
  }
  .confirm .row {
    display: flex;
    gap: 6px;
    justify-content: flex-end;
  }
  .status {
    flex: none;
    padding: 4px 14px 6px;
    font-size: 12px;
    color: var(--muted);
  }
  .status.err {
    color: var(--danger);
  }
  .grip {
    position: absolute;
    right: 0;
    bottom: 0;
    width: 14px;
    height: 14px;
    cursor: nwse-resize;
    background: linear-gradient(135deg, transparent 50%, color-mix(in srgb, currentColor 22%, transparent) 50%, transparent 62%, color-mix(in srgb, currentColor 22%, transparent) 62%, transparent 74%);
    opacity: 0.6;
  }
</style>
