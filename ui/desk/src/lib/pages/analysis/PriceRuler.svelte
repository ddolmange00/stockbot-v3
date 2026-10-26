<script lang="ts">
  /**
   * 주문 창의 가격 눈금(정민님 10-19 확정 시안) — 손절선 · 본절 · 무효 · 평단 · 지금 · 익절선 또는 매수 차수, 매도1 · 매수1(작은 표지)을
   * 한 줄 위에. 이름표는 위 · 아래 두 줄씩(겹치면 바깥 줄 — `placeMarks`). 가격은 서버 값과 사람이 친 줄 그대로.
   */
  import { viewport } from '../../shell/viewport.svelte';
  import { placeMarks, scaleOf, type Mark } from './priceRuler';

  let { marks, now = null, avg = null, fmt = String }: { marks: readonly Mark[]; now?: number | null; avg?: number | null; fmt?: (p: number) => string } = $props();

  /** 눈금 폭(그림 단위). 폰(≤ 760px)은 좁은 폭으로 그려 화면 폭에 늘린다 — 이름표 9.5 단위가 약 13px 로 보인다(겹침 계산은 같은 단위). */
  const W = $derived(viewport.narrow ? 256 : 352);
  const extra = $derived([now, avg].filter((p): p is number => p !== null && Number.isFinite(p)));
  const placed = $derived(placeMarks(marks, extra, W, 16, fmt));
  const x = $derived(scaleOf(marks, extra, W));
  const Y = { up: [24, 11], down: [62, 75] } as const;
  const aria = $derived(`가격 눈금: ${placed.map((p) => p.text).join(', ')}${now !== null ? `, 지금 ${fmt(now)}` : ''}`);
</script>

{#if placed.length || now !== null}
  <svg viewBox="0 0 {W} 84" role="img" aria-label={aria}>
    <line x1="4" x2={W - 4} y1="42" y2="42" class="axis" />
    {#if x && avg !== null}{@const ax = x(avg)}<path d="M{ax - 4} 42L{ax} 38L{ax + 4} 42L{ax} 46Z" class="avg" />{/if}
    {#if x && now !== null}{@const nx = x(now)}<path d="M{nx - 5} 50L{nx + 5} 50L{nx} 43Z" class="now" />{/if}
    {#each placed as p (p.key)}
      {@const ty = Y[p.side][p.row]}
      <g class="mk {p.tone}">
        <line x1={p.x} x2={p.x} y1={p.side === 'up' ? ty + 3 : 42} y2={p.side === 'up' ? 42 : ty - 9} />
        <circle cx={p.x} cy="42" r={p.small ? 2.2 : 4} class:hollow={p.tone === 'leg' || p.tone === 'inval'} />
        <text x={p.x} y={ty}>{p.text}</text>
      </g>
    {/each}
  </svg>
{/if}

<style>
  svg {
    display: block;
    width: 100%;
    height: auto;
    margin-top: 2px;
  }

  .axis {
    stroke: var(--line2);
    stroke-width: 2;
  }

  .avg {
    fill: var(--ink3);
  }

  .now {
    fill: var(--ink);
  }

  .mk line {
    stroke: currentColor;
    stroke-width: 1;
  }

  .mk circle {
    fill: currentColor;
    stroke: currentColor;
    stroke-width: 1.6;
  }

  .mk circle.hollow {
    fill: var(--s1);
  }

  .mk text {
    fill: currentColor;
    font-family: var(--f-mono);
    font-size: 9.5px;
    text-anchor: middle;
  }

  .stop,
  .breakeven {
    color: var(--down);
  }

  .tp,
  .leg {
    color: var(--up);
  }

  .inval,
  .avg,
  .quote {
    color: var(--ink2);
  }

  .now {
    color: var(--ink);
  }
</style>
