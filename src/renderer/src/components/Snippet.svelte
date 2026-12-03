<script lang="ts">
  import type { Segment } from '@shared/types.ts';

  let { segments }: { segments: Segment[] } = $props();
</script>

<span class="snippet"
  >{#each segments as s, i (i)}{#if s.br}<span class="br" aria-label="줄바꿈">↵</span>{:else if s.h}<mark>{s.t}</mark
      >{:else}{s.t}{/if}{/each}</span
>

<style>
  .snippet {
    white-space: pre-wrap;
  }
  .br {
    color: var(--faint);
    font-size: 0.9em;
    margin: 0 0.4em;
  }
</style>
