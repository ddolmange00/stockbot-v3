<script lang="ts">
  /**
   * 구획 상태 한 줄(§15 state · §4.6) — 상태 색 점 + "LIVE · as-of …" + 기준일. STALE 이면 호박 점(글자는 흐리게), 사유는 문장과 툴팁(키보드 포커스로도).
   * 구획이 없어 상태가 null 이면 `missing` 문장(사유)을 흐리게.
   */
  import type { SectionState } from '../../data/briefing';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { stateLine } from './view';

  let { state, date = null, missing = '구획 상태 없음' }: { state: SectionState | null; date?: string | null; missing?: string } = $props();

  const line = $derived(state ? stateLine(state, now.ms) : null);
</script>

<p class="sl">
  {#if line}
    <span class="st tone-{line.tone}" use:tip={line.tip}><span class="dot" aria-hidden="true"></span>{line.text}</span>
  {:else}
    <span class="st tone-muted">{missing}</span>
  {/if}
  {#if date}<span class="date tnum">{date}</span>{/if}
</p>

<style>
  .sl {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 10px;
    min-width: 0;
    font-size: var(--fs-12);
    line-height: 18px;
  }

  .st {
    min-width: 0;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dot {
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: currentColor;
  }

  .tone-ok .dot {
    color: var(--ok);
  }

  /* 상태 색은 점에만 — 글자는 흐리게(§4.6 2026-09-27 "주의 문구가 사방에 너무 많아"). */
  .tone-warn .dot {
    color: var(--warn);
  }

  .tone-crit .dot {
    color: var(--crit);
  }

  .date {
    color: var(--ink2);
  }
</style>
