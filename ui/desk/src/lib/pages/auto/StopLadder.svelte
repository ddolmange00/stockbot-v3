<script lang="ts">
  /**
   * 진입가 E > 무효선 X(종가 판정) > 하드 손절 H(장중 즉시) — 세 가격을 위에서 아래로, 사이 간격(원·%)과 함께(정민님 2026-10-13).
   * 값은 러너 시나리오 그대로(`stopLadder.ts`). 무채색 — 강조는 굵기, 색은 쓰지 않는다(규약 ①).
   */
  import { tip } from '../../shell/tooltip.svelte';
  import { decimalText } from './view';
  import { BEFORE_ENTRY, stopLadder } from './stopLadder';

  let { entry, x, h, unit = '' }: { entry: string | null; x: string | null; h: string | null; unit?: string } = $props();

  const l = $derived(stopLadder({ entry, x, h }));
</script>

<ol class="ladder" use:tip={BEFORE_ENTRY}>
  {#each l.steps as s, i (s.key)}
    <li class="step">
      <span class="name">{s.name}</span>
      <span class="px tnum">{s.price !== null ? decimalText(s.price) : s.key === 'X' ? '이 시나리오에 없음(옛 모형)' : '—'}</span>
      {#if s.key !== 'E'}<span class="note">{s.note}</span>{/if}
    </li>
    {#if i < l.gaps.length}
      {@const g = l.gaps[i]}
      <li class="gap tnum">↓ {g.amount !== null ? `${decimalText(g.amount)}${unit}` : '—'}{g.pct ? ` · ${g.pct}` : ''}</li>
    {/if}
  {/each}
</ol>
<p class="before">{BEFORE_ENTRY}</p>

<style>
  .ladder {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .step {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0 12px;
  }

  .name {
    color: var(--ink);
    font-weight: 600;
  }

  .px {
    text-align: right;
    color: var(--ink);
  }

  .note {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .gap {
    padding-left: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .before {
    margin-top: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
