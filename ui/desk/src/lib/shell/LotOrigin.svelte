<script lang="ts">
  /** 로트를 연 쪽 한 낱말(사람 로트 · 자동 로트) — 근거는 툴팁. 값이 없으면 서버 사유. */
  import { reasonText } from '../blank';
  import { LOT_ORIGIN_WORD, lotOriginTip } from './lotOrigin';
  import { tip } from './tooltip.svelte';

  let { origin, why = null }: { origin: string | null; why?: string | null } = $props();
</script>

{#if origin !== null && LOT_ORIGIN_WORD[origin]}
  <span class="origin" class:human={origin === 'HUMAN'} use:tip={lotOriginTip(origin)}>{LOT_ORIGIN_WORD[origin]}</span>
{:else}
  <span class="origin dim" use:tip={reasonText(why)}>연 쪽 —</span>
{/if}

<style>
  .origin {
    white-space: nowrap;
  }

  .human {
    font-weight: 600;
    color: var(--ink);
  }

  .dim {
    color: var(--ink3);
  }
</style>
