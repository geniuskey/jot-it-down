<script lang="ts">
  import { onMount } from 'svelte';
  import type { AiStatus, AiTestResult, AppInfo, Settings, SettingsPatch, ShortcutStatus } from '@shared/types.ts';
  import { errorMessage, isWeb, rpc, shell } from '../lib/bridge.ts';
  import { shortDate } from '../lib/format.ts';
  import ShortcutInput from './ShortcutInput.svelte';

  interface Props {
    settings: Settings;
    ai: AiStatus | null;
    onclose: () => void;
    ontoast: (text: string) => void;
  }
  let { settings, ai, onclose, ontoast }: Props = $props();

  let shortcutStatus = $state<ShortcutStatus | null>(null);
  let info = $state<AppInfo | null>(null);
  let baseUrl = $state('');
  let test = $state<AiTestResult | null>(null);
  let testing = $state(false);
  let error = $state('');
  let exporting = $state(false);

  const chatModels = $derived.by(() => {
    const names = (test?.models ?? []).filter((m) => !m.embedding).map((m) => m.name);
    if (settings.ai.chatModel && !names.includes(settings.ai.chatModel)) names.unshift(settings.ai.chatModel);
    return names;
  });
  const embedModels = $derived.by(() => {
    const names = (test?.models ?? []).filter((m) => m.embedding).map((m) => m.name);
    if (settings.ai.embedModel && !names.includes(settings.ai.embedModel)) names.unshift(settings.ai.embedModel);
    return names;
  });
  const sizeOf = (name: string) => test?.models.find((m) => m.name === name)?.sizeGb;

  async function update(patch: SettingsPatch) {
    error = '';
    try {
      await rpc('settings.update', patch);
      if (patch.shortcuts) shortcutStatus = await shell('shortcutStatus', {});
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function testConnection() {
    testing = true;
    error = '';
    try {
      test = await rpc('ai.test', { baseUrl });
      if (test.ok) {
        const patch: SettingsPatch['ai'] = { baseUrl };
        // 아직 모델을 고르지 않았다면 알맞아 보이는 것을 미리 골라 둔다.
        if (!settings.ai.chatModel) {
          const chats = test.models.filter((m) => !m.embedding).sort((a, b) => b.sizeGb - a.sizeGb);
          if (chats[0]) patch.chatModel = chats[0].name;
        }
        if (!settings.ai.embedModel) {
          const emb = test.models.find((m) => m.embedding);
          if (emb) patch.embedModel = emb.name;
        }
        await update({ ai: patch });
      }
    } finally {
      testing = false;
    }
  }

  async function exportMd(mode: 'single' | 'folder') {
    exporting = true;
    try {
      const r = await shell('exportMarkdown', { mode });
      if (r && r.count >= 0) ontoast(`메모 ${r.count}개를 내보냈어요: ${r.path}`);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      exporting = false;
    }
  }

  async function retry() {
    await rpc('ai.retry', {});
  }

  async function reanalyze() {
    if (!confirm('모든 메모를 다시 분석할까요? 직접 고친 제목·태그와 숨긴 추천은 그대로 둡니다.')) return;
    await rpc('ai.reanalyzeAll', {});
  }

  function stateText(s: AiStatus | null): string {
    if (!s) return '';
    switch (s.state) {
      case 'off':
        return '꺼짐';
      case 'needs-setup':
        return '모델을 골라 주세요';
      case 'offline':
        return '연결 끊김';
      case 'working':
        return '분석 중';
      default:
        return '연결됨';
    }
  }

  onMount(() => {
    baseUrl = settings.ai.baseUrl;
    void shell('shortcutStatus', {}).then((s) => (shortcutStatus = s));
    void rpc('app.info', {}).then((i) => (info = i));
    if (settings.ai.enabled) void testConnection();
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onclose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
</script>

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="sheet" role="dialog" aria-label="설정" data-testid="settings">
    <header>
      <h2>설정</h2>
      <button class="btn ghost" onclick={onclose} aria-label="닫기">닫기</button>
    </header>

    {#if error}<p class="error">{error}</p>{/if}

    <section>
      <h3>단축키</h3>
      <p class="hint">앱이 실행 중이면 다른 프로그램을 쓰다가도 바로 열 수 있어요.</p>
      {#each [{ key: 'capture', label: '새 메모' }, { key: 'search', label: '검색' }] as row (row.key)}
        {@const k = row.key as 'capture' | 'search'}
        <div class="row">
          <span class="name">{row.label}</span>
          <ShortcutInput value={settings.shortcuts[k]} label={row.label} onchange={(acc) => void update({ shortcuts: { [k]: acc } })} />
          {#if shortcutStatus}
            {#if shortcutStatus[k].registered}
              <span class="ok">사용 중</span>
            {:else}
              <span class="bad">{shortcutStatus[k].error ?? '등록 안 됨'}</span>
            {/if}
          {/if}
        </div>
      {/each}
      {#if !isWeb}
        <label class="check">
          <input type="checkbox" checked={settings.launchAtLogin} onchange={(e) => void update({ launchAtLogin: e.currentTarget.checked })} />
          Windows를 시작하면 자동으로 실행(트레이에서 대기)
        </label>
      {/if}
    </section>

    <section>
      <h3>AI 관련 메모 · 자동 정리</h3>
      <p class="hint">
        직접 연결한 Ollama로만 메모를 보내요. 꺼 두어도 쓰기·검색은 그대로 됩니다. 계정이나 유료 API는 필요 없어요.
      </p>
      <label class="check">
        <input
          type="checkbox"
          checked={settings.ai.enabled}
          onchange={(e) => void update({ ai: { enabled: e.currentTarget.checked } })}
          data-testid="ai-enabled"
        />
        AI 사용
      </label>
      <div class="row">
        <span class="name">Ollama 주소</span>
        <input
          class="field url"
          bind:value={baseUrl}
          onkeydown={(e) => e.key === 'Enter' && void testConnection()}
          placeholder="http://mac-studio.local:11434"
          spellcheck="false"
          data-testid="ollama-url"
        />
        <button class="btn" onclick={() => void testConnection()} disabled={testing}>
          {#if testing}<span class="spin"></span>{/if} 연결 확인
        </button>
      </div>
      {#if test}
        <p class={test.ok ? 'ok-line' : 'error'}>
          {test.ok ? `연결됨 · Ollama ${test.version} · 모델 ${test.models.length}개` : test.error}
        </p>
      {/if}
      <div class="row">
        <span class="name">글 모델</span>
        <select class="field" value={settings.ai.chatModel} onchange={(e) => void update({ ai: { chatModel: e.currentTarget.value } })}>
          <option value="">(고르기)</option>
          {#each chatModels as m (m)}<option value={m}>{m}{sizeOf(m) ? ` · ${sizeOf(m)}GB` : ''}</option>{/each}
        </select>
      </div>
      <div class="row">
        <span class="name">임베딩 모델</span>
        <select class="field" value={settings.ai.embedModel} onchange={(e) => void update({ ai: { embedModel: e.currentTarget.value } })}>
          <option value="">사용 안 함 (글자 겹침만)</option>
          {#each embedModels as m (m)}<option value={m}>{m}</option>{/each}
        </select>
      </div>
      <p class="hint">
        글 모델이 제목·태그를 붙이고 관련 여부를 판단해요. 4B급 작은 모델은 빠르지만 덜 정확하니, 여유가 있으면 14B 이상을
        권해요. 임베딩 모델은 표현이 다른 관련 메모를 찾는 데 쓰여요.
      </p>
      {#if ai && ai.enabled}
        <div class="status">
          <span class="dot {ai.state}"></span>
          <span>{stateText(ai)}</span>
          <span class="muted">대기 {ai.pending} · 실패 {ai.failed}</span>
          {#if ai.lastError}<span class="error small">{ai.lastError}</span>{/if}
          {#if ai.nextRetryAt}<span class="muted small">{shortDate(ai.nextRetryAt)} 다시 시도 예정</span>{/if}
          <span class="grow"></span>
          <button class="btn small" onclick={() => void retry()}>다시 시도</button>
          <button class="btn small ghost" onclick={() => void reanalyze()}>모두 다시 분석</button>
        </div>
      {/if}
    </section>

    <section>
      <h3>내보내기</h3>
      <p class="hint">모든 메모 원문을 Markdown으로 저장해요. 메모마다 작성·수정 시각과 태그가 함께 남아요.</p>
      <div class="row">
        <button class="btn" onclick={() => void exportMd('single')} disabled={exporting}>파일 하나로 내보내기</button>
        {#if !isWeb}
          <button class="btn" onclick={() => void exportMd('folder')} disabled={exporting}>메모별 파일로 내보내기</button>
        {/if}
      </div>
    </section>

    {#if info}
      <section>
        <h3>데이터</h3>
        <div class="row">
          <span class="name">저장 위치</span>
          <code class="path">{info.dataDir}</code>
          {#if !isWeb}<button class="btn small" onclick={() => void shell('openDataDir', {})}>폴더 열기</button>{/if}
        </div>
        <p class="hint">메모 {info.memoCount}개 · 일단적어 {info.version}</p>
      </section>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(20 18 14 / 30%);
    display: flex;
    justify-content: flex-end;
    z-index: 20;
  }
  .sheet {
    width: min(620px, 100%);
    height: 100%;
    overflow-y: auto;
    background: var(--surface);
    box-shadow: var(--shadow);
    padding: 0 28px 40px;
  }
  header {
    position: sticky;
    top: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 18px 0 10px;
    background: var(--surface);
    z-index: 1;
  }
  h2 {
    margin: 0;
    font-size: 19px;
  }
  h3 {
    margin: 0 0 4px;
    font-size: 15px;
  }
  section {
    padding: 18px 0;
    border-top: 1px solid var(--border);
  }
  .hint {
    margin: 0 0 12px;
    font-size: 13px;
    color: var(--muted);
  }
  .row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin: 8px 0;
  }
  .name {
    width: 92px;
    font-size: 13.5px;
    color: var(--text-2);
  }
  .url {
    flex: 1;
    min-width: 200px;
  }
  select.field {
    flex: 1;
    min-width: 200px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 10px 0;
    font-size: 13.5px;
  }
  .ok {
    font-size: 12.5px;
    color: var(--ok);
  }
  .bad {
    font-size: 12.5px;
    color: var(--danger);
  }
  .ok-line {
    margin: 0 0 6px 102px;
    font-size: 12.5px;
    color: var(--ok);
  }
  .error {
    color: var(--danger);
    font-size: 13px;
    margin: 4px 0 8px;
  }
  .small {
    font-size: 12px;
  }
  .status {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    font-size: 13px;
  }
  .grow {
    flex: 1;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--faint);
  }
  .dot.idle {
    background: var(--ok);
  }
  .dot.working {
    background: var(--ai);
  }
  .dot.offline,
  .dot.needs-setup {
    background: var(--warn);
  }
  .path {
    flex: 1;
    min-width: 0;
    font-family: var(--mono);
    font-size: 12px;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--surface-2);
    overflow-wrap: anywhere;
  }
</style>
