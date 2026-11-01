<script lang="ts">
  /**
   * 시나리오 경로(시안 A) — 분석 때 일봉 종가 → 지금 점 → 진입 → 목표 1(강조색 점선), 시나리오와 다른 관점의 손절 · 목표를 가로 점선으로.
   * 좌표는 `pathModel`(서버 가격 그대로) — 그림은 판단을 더하지 않는다. 폭은 칸 폭을 재서 글자 크기가 늘거나 줄지 않게.
   */
  import type { AiInsight } from '../../../data/aiInsight';
  import { pathModel } from './insightView';

  let { insight, height = 240 }: { insight: AiInsight; height?: number } = $props();

  let width = $state(0);
  const label = $derived(width < 420 ? 128 : 168);
  const m = $derived(width > 0 ? pathModel(insight, width, height, label) : null);
  const name = $derived(
    m === null || m.lines.length === 0 ? '시나리오 경로' : `시나리오 경로 — ${m.lines.map((l) => l.label).join(', ')}`,
  );
</script>

<div class="path" bind:clientWidth={width}>
  {#if m && (m.closes || m.lines.length)}
    <svg viewBox="0 0 {m.width} {m.height}" width={m.width} height={m.height} role="img" aria-label={name}>
      {#each m.lines as l (l.label)}
        <line class="lvl {l.tone}" x1="8" x2={m.lineEnd} y1={l.y} y2={l.y} />
        <text class="lbl {l.tone}" x={m.lineEnd + 6} y={l.labelY + 4}>{l.label}</text>
      {/each}
      {#if m.closes}<polyline class="closes" points={m.closes} />{/if}
      {#if m.plan}<polyline class="plan" points={m.plan} />{/if}
      {#if m.now}
        <circle class="now" cx={m.now.x} cy={m.now.y} r="4" />
        <text class="nowl" x={m.now.x - 10} y={m.now.y + 18}>지금</text>
      {/if}
    </svg>
  {/if}
</div>

<style>
  .path {
    min-width: 0;
  }

  svg {
    display: block;
    overflow: visible;
  }

  text {
    font-family: var(--f-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .lvl {
    stroke-width: 1;
    stroke-dasharray: 4 4;
  }

  .lvl.tp,
  .lbl.tp {
    stroke: var(--up);
    fill: var(--up);
  }

  .lvl.sl,
  .lbl.sl {
    stroke: var(--down);
    fill: var(--down);
  }

  .lvl.entry,
  .lbl.entry {
    stroke: var(--ink2);
    fill: var(--ink);
  }

  .lbl {
    stroke: none;
  }

  .closes {
    fill: none;
    stroke: var(--ink2);
    stroke-width: 1.5;
  }

  .plan {
    fill: none;
    stroke: var(--pt);
    stroke-width: 1.5;
    stroke-dasharray: 3 4;
  }

  .now {
    fill: var(--pt);
  }

  .nowl {
    fill: var(--pt-ink);
  }
</style>
