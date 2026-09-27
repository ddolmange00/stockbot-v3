<script lang="ts">
  /**
   * 구획 끝 작은 "출처" 표지 — 리비전 해시 · 원천 id · 기준 시각 · 규칙 판본 같은 메타는 본문 대신 여기(올리거나 누르거나 포커스하면).
   * 줄이 없으면 그리지 않는다.
   */
  import { tip } from '../../shell/tooltip.svelte';

  let { lines, label = '출처' }: { lines: readonly (string | null | undefined | false)[]; label?: string } = $props();

  const text = $derived(lines.filter((l): l is string => typeof l === 'string' && l.length > 0).join(' · '));
</script>

{#if text}<button type="button" class="src" use:tip={text} aria-label="{label} — {text}">{label}</button>{/if}

<style>
  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  .src:hover,
  .src:focus-visible {
    color: var(--ink2);
  }
</style>
