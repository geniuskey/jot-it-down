<script lang="ts">
  import { onMount, tick } from 'svelte';
  import type { Draft, Memo } from '@shared/types.ts';
  import { ApiError, errorMessage, isMac, onCoreEvent, onSignal, rpc, shell } from '../lib/bridge.ts';
  import { displayTitle, firstLine, shortDate } from '../lib/format.ts';
  import { composing, mod } from '../lib/keys.ts';
  import { handleListEnter } from '../lib/mdedit.ts';

  let body = $state('');
  let drafts = $state<Draft[]>([]);
  let status = $state<'idle' | 'saving' | 'saved' | 'error' | 'empty'>('idle');
  let error = $state('');
  let lastSaved = $state<Memo | null>(null);
  let showDrafts = $state(false);
  let textarea: HTMLTextAreaElement;

  let draftId: string | null = null;
  let draftTimer: ReturnType<typeof setTimeout> | null = null;
  let chain: Promise<unknown> = Promise.resolve();
  let busy = false;
  let imeActive = false;
  let saveAfterIme = false;
  /** 조합이 끝난 뒤 저장할 때 스티커로 붙일지(Ctrl+Shift+Enter). */
  let saveAsSticky = false;
  let saveAfterImeTimer: ReturnType<typeof setTimeout> | null = null;
  let emptyTimer: ReturnType<typeof setTimeout> | null = null;

  const modKey = isMac ? '⌘' : 'Ctrl';
  const otherDrafts = $derived(drafts.filter((d) => d.id !== draftId));

  function newId(): string {
    return globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  }

  function focusEditor() {
    void tick().then(() => textarea?.focus());
  }

  async function refreshDrafts() {
    try {
      drafts = await rpc('draft.list', {});
    } catch {
      /* 목록은 다음 기회에 */
    }
  }

  // 입력하는 동안 0.3초마다 초안으로 보관한다: 창을 닫거나 앱이 꺼져도 남는다.
  function scheduleDraft() {
    if (draftTimer) clearTimeout(draftTimer);
    draftTimer = setTimeout(() => void flushDraft(), 300);
  }

  async function writeDraft(): Promise<boolean> {
    const text = textarea?.value ?? body;
    if (!text.trim()) {
      if (draftId) await rpc('draft.delete', { id: draftId }).catch(() => {});
      return true;
    }
    draftId ??= newId();
    try {
      await rpc('draft.save', { id: draftId, body: text });
      if (status === 'error' && error.startsWith('초안')) {
        status = 'idle';
        error = '';
      }
      return true;
    } catch (e) {
      status = 'error';
      error = `초안을 보관하지 못했습니다. 창을 닫기 전에 내용을 복사해 두세요. (${errorMessage(e)})`;
      return false;
    }
  }

  function flushDraft(): Promise<boolean> {
    if (draftTimer) {
      clearTimeout(draftTimer);
      draftTimer = null;
    }
    const p = chain.then(writeDraft);
    chain = p.catch(() => {});
    return p;
  }

  function reset() {
    body = '';
    if (textarea) textarea.value = '';
    draftId = null;
    showDrafts = false;
    if (status !== 'saved') {
      status = 'idle';
      error = '';
    }
  }

  /** 저장하고 닫는다. asSticky 면 바탕화면에 스티커로 붙인다. */
  async function save(asSticky = false) {
    if (busy) return;
    const text = textarea.value;
    if (!text.trim()) {
      status = 'empty';
      if (emptyTimer) clearTimeout(emptyTimer);
      emptyTimer = setTimeout(() => status === 'empty' && (status = 'idle'), 1600);
      return;
    }
    busy = true;
    status = 'saving';
    error = '';
    if (draftTimer) clearTimeout(draftTimer);
    await chain; // 보관 중인 초안 쓰기가 끝난 뒤에 저장해야 초안이 되살아나지 않는다.
    try {
      lastSaved = await rpc('memo.create', { body: text, draftId });
      status = 'saved';
      reset();
      if (asSticky) {
        // 입력창을 먼저 비키고 스티커를 띄워야 스티커가 앞에 선다.
        status = 'idle';
        await shell('hide', { reason: 'saved' });
        await shell('openSticky', { memoId: lastSaved.id }).catch(() => {});
        return;
      }
      await new Promise((r) => setTimeout(r, 450));
      status = 'idle';
      await shell('hide', { reason: 'saved' });
    } catch (e) {
      status = 'error';
      error =
        e instanceof ApiError && e.code === 'EMPTY'
          ? '빈 메모는 저장하지 않아요.'
          : `저장하지 못했습니다. 쓴 내용은 초안으로 남겨 두었어요. (${errorMessage(e)})`;
      await flushDraft();
    } finally {
      busy = false;
    }
  }

  /** 닫기: 초안을 먼저 보관하고, 다음 새 메모는 빈 화면에서 시작한다. */
  async function close() {
    if (busy) return;
    busy = true;
    try {
      if (!(await flushDraft())) return; // 보관에 실패하면 창을 닫지 않는다.
      reset();
      await shell('hide', { reason: 'closed' });
      void refreshDrafts();
    } finally {
      busy = false;
    }
  }

  async function loadDraft(id: string) {
    if (id === draftId) return;
    await flushDraft();
    const d = await rpc('draft.get', { id }).catch(() => null);
    showDrafts = false;
    if (!d) {
      void refreshDrafts();
      return;
    }
    draftId = d.id;
    body = d.body;
    textarea.value = d.body;
    status = 'idle';
    error = '';
    await tick();
    textarea.focus();
    textarea.setSelectionRange(d.body.length, d.body.length);
    textarea.scrollTop = textarea.scrollHeight;
    void refreshDrafts();
  }

  async function openLast() {
    const id = lastSaved?.id;
    if (id == null) return;
    await close();
    await shell('openMain', { memoId: id });
  }

  async function openAllDrafts() {
    await close();
    await shell('openMain', { view: 'drafts' });
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && mod(e)) {
      e.preventDefault();
      // 한글 조합 중이면 조합이 끝난 뒤(마지막 글자까지 확정된 뒤)에 저장한다.
      if (composing(e) || imeActive) {
        saveAfterIme = true;
        saveAsSticky = e.shiftKey;
        if (saveAfterImeTimer) clearTimeout(saveAfterImeTimer);
        saveAfterImeTimer = setTimeout(() => (saveAfterIme = false), 800);
        return;
      }
      void save(e.shiftKey);
      return;
    }
    if (e.key === 'Escape') {
      if (composing(e) || imeActive) return;
      e.preventDefault();
      if (showDrafts) showDrafts = false;
      else void close();
    }
  }

  function onCompositionEnd() {
    imeActive = false;
    if (saveAfterIme) {
      saveAfterIme = false;
      const asSticky = saveAsSticky;
      setTimeout(() => void save(asSticky), 0);
    }
  }

  onMount(() => {
    focusEditor();
    void refreshDrafts();
    const offSignal = onSignal(async (s) => {
      if (s.type === 'capture-open') {
        showDrafts = false;
        if (s.draftId) {
          await loadDraft(s.draftId);
        } else if (s.fresh && textarea.value.trim()) {
          // 숨겨진 채 남아 있던 내용은 초안으로 보내고 빈 입력창으로 시작한다.
          await flushDraft();
          reset();
        }
        if (s.fresh && status !== 'error') status = 'idle';
        void refreshDrafts();
        focusEditor();
      } else if (s.type === 'capture-close-requested') {
        void close();
      }
    });
    const offEvent = onCoreEvent((e) => {
      if (e.type === 'drafts-changed') void refreshDrafts();
    });
    const onFocus = () => {
      if (!showDrafts) textarea?.focus();
    };
    const onUnload = () => void flushDraft();
    window.addEventListener('focus', onFocus);
    window.addEventListener('beforeunload', onUnload);
    return () => {
      offSignal();
      offEvent();
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('beforeunload', onUnload);
    };
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="capture" class:saved={status === 'saved'}>
  <!-- 테두리 없는 창: 머리띠를 끌어 옮긴다(단추·입력란은 제외). -->
  <header class="bar" data-tauri-drag-region="deep">
    <span class="brand">일단적어</span>
    <span class="grow"></span>
    {#if otherDrafts.length}
      <button class="pill" class:on={showDrafts} onclick={() => (showDrafts = !showDrafts)} title="쓰다 만 초안 이어 쓰기">
        초안 {otherDrafts.length}
      </button>
    {/if}
    <button class="x" onclick={() => void close()} aria-label="닫기 (초안 보관)" title="닫기 (Esc, 초안 보관)">×</button>
  </header>

  <textarea
    bind:this={textarea}
    bind:value={body}
    oninput={scheduleDraft}
    onkeydown={(e) => !imeActive && handleListEnter(e, textarea)}
    oncompositionstart={() => (imeActive = true)}
    oncompositionend={onCompositionEnd}
    placeholder="일단 적어."
    spellcheck="false"
    aria-label="새 메모"
    data-testid="capture-input"
  ></textarea>

  {#if showDrafts}
    <div class="drafts" role="dialog" aria-label="초안">
      <div class="drafts-head">
        <span>쓰다 만 초안</span>
        <button class="link" onclick={() => void openAllDrafts()}>모두 보기</button>
      </div>
      {#each otherDrafts.slice(0, 6) as d (d.id)}
        <button class="draft" onclick={() => void loadDraft(d.id)}>
          <span class="draft-text">{firstLine(d.body, 60) || '(빈 줄)'}</span>
          <span class="draft-time">{shortDate(d.updatedAt)}</span>
        </button>
      {/each}
    </div>
  {/if}

  <footer class="foot">
    <div class="msg" role="status" aria-live="polite">
      {#if status === 'error'}
        <span class="error">{error}</span>
      {:else if status === 'empty'}
        <span class="warn">빈 메모는 저장하지 않아요.</span>
      {:else if status === 'saving'}
        <span class="muted"><span class="spin"></span> 저장 중…</span>
      {:else if lastSaved}
        <button class="link" onclick={() => void openLast()} title="방금 저장한 메모 열기">
          ✓ 저장됨 · {displayTitle(lastSaved)}
        </button>
      {/if}
    </div>
    <div class="hints">
      <span><kbd>{modKey}</kbd>+<kbd>Enter</kbd> 저장</span>
      <span title="저장하고 바탕화면에 스티커 메모로 붙여요"><kbd>Shift</kbd> 함께 → 스티커</span>
      <span><kbd>Esc</kbd> 닫기</span>
    </div>
  </footer>

  {#if status === 'saved'}
    <div class="done" aria-hidden="true"><span class="check">✓</span> 저장됨</div>
  {/if}
</div>

<style>
  .capture {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--surface);
    border: 1px solid var(--border-strong);
    border-radius: 0;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 34px;
    padding: 0 6px 0 14px;
    user-select: none;
  }
  .brand {
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--faint);
  }
  .grow {
    flex: 1;
  }
  .pill {
    height: 22px;
    padding: 0 9px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    font-size: 12px;
    color: var(--text-2);
  }
  .pill.on,
  .pill:hover {
    border-color: var(--accent);
    color: var(--accent-text);
  }
  .x {
    width: 28px;
    height: 26px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--muted);
    font-size: 19px;
    line-height: 1;
  }
  .x:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  textarea {
    flex: 1;
    width: 100%;
    resize: none;
    border: 0;
    outline: none;
    background: transparent;
    padding: 4px 18px 12px;
    font-size: 16.5px;
    line-height: 1.65;
    word-break: break-word;
  }
  textarea::placeholder {
    color: var(--faint);
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 36px;
    padding: 6px 12px 8px 16px;
    border-top: 1px solid var(--border);
    font-size: 12.5px;
  }
  .msg {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .hints {
    display: flex;
    gap: 12px;
    color: var(--muted);
    white-space: nowrap;
  }
  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent-text);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .link:hover {
    text-decoration: underline;
  }
  .error {
    color: var(--danger);
    white-space: normal;
  }
  .warn {
    color: var(--warn);
  }
  .drafts {
    position: absolute;
    top: 36px;
    right: 8px;
    width: min(340px, calc(100% - 16px));
    max-height: calc(100% - 90px);
    overflow: auto;
    background: var(--surface);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: var(--shadow);
    padding: 6px;
    z-index: 2;
  }
  .drafts-head {
    display: flex;
    justify-content: space-between;
    padding: 4px 8px 6px;
    font-size: 12px;
    color: var(--muted);
  }
  .draft {
    display: flex;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    padding: 7px 8px;
    border: 0;
    border-radius: 6px;
    background: none;
    text-align: left;
  }
  .draft:hover {
    background: var(--surface-2);
  }
  .draft-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .draft-time {
    font-size: 11.5px;
    color: var(--faint);
    white-space: nowrap;
  }
  .done {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    grid-auto-flow: column;
    gap: 10px;
    align-items: center;
    background: color-mix(in srgb, var(--surface) 88%, transparent);
    font-size: 18px;
    font-weight: 600;
    color: var(--ok);
    animation: pop 0.18s ease-out;
  }
  .check {
    display: inline-grid;
    place-content: center;
    width: 34px;
    height: 34px;
    border-radius: 50%;
    background: var(--ok);
    color: var(--surface);
    font-size: 19px;
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: scale(0.97);
    }
  }
</style>
