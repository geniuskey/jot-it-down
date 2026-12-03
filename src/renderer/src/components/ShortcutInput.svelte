<script lang="ts">
  import { isMac } from '../lib/bridge.ts';
  import { formatAccelerator, toAccelerator } from '../lib/keys.ts';

  interface Props {
    value: string;
    label: string;
    onchange: (acc: string) => void;
  }
  let { value, label, onchange }: Props = $props();
  let recording = $state(false);

  function onKeydown(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') {
      recording = false;
      return;
    }
    const acc = toAccelerator(e);
    if (acc) {
      recording = false;
      if (acc !== value) onchange(acc);
    }
  }
</script>

<button
  class="shortcut"
  class:rec={recording}
  onclick={() => (recording = !recording)}
  onkeydown={onKeydown}
  onblur={() => (recording = false)}
  aria-label={`${label} 단축키 바꾸기`}
>
  {#if recording}
    새 단축키를 누르세요 (Esc 취소)
  {:else}
    {#each formatAccelerator(value, isMac).split(isMac ? '' : '+') as k, i (i)}<kbd>{k}</kbd>{/each}
  {/if}
</button>

<style>
  .shortcut {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 150px;
    height: 32px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-strong);
    background: var(--surface);
    font-size: 13px;
  }
  .shortcut:hover {
    border-color: var(--accent);
  }
  .shortcut.rec {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 18%, transparent);
    color: var(--accent-text);
  }
</style>
