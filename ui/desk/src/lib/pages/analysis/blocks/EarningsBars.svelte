<script lang="ts">
  /**
   * 실적 추이(정민님 10-19) — 기간마다 매출 · 영업이익 · 순이익 막대 셋을 붙인 한 묶음. 막대 폭은 고정(28px, 묶음 안 5px)이라 기간이 적어도
   * 막대가 넓어지지 않고 묶음 사이만 화면 폭으로 벌어진다. 막대 높이는 이 차트 안 최대 절댓값 대비 배치일 뿐 값이 아니다(값은 이름표 · 툴팁, 서버 값 그대로).
   * 이름표 = 막대 위 가로 짧은 표기(216B · 4.3조 · 1,624억), 겹치면 한 줄 엇갈림(earningsLayout). 세운 글자 없음.
   * 계열 구분 = 무채색 세 단(매출 흐림 → 순이익 진함). 음수는 0 선 아래로, 이름표도 아래.
   */
  import { tip } from '../../../shell/tooltip.svelte';
  import type { FinancialGroup } from '../../../data/financialComparison';
  import { BAR, GAP, layoutBars, PLOT } from '../earningsLayout';
  import { cellOf, cellText, STATEMENT_ROWS, type FinView, type PeriodCol } from '../financialsModel';

  let { cols, view, group }: { cols: readonly PeriodCol[]; view: FinView; group: FinancialGroup | null } = $props();

  const SERIES = STATEMENT_ROWS.filter((r) => r.key === 'revenue' || r.key === 'operating_profit' || r.key === 'net_income');

  const cells = $derived(cols.map((c) => SERIES.map((r) => ({ r, cell: cellOf(view, c, r, group) }))));
  const texts = $derived(cols.map((c, gi) => cells[gi].map(({ r, cell }) => (cell.value === null ? '—' : cellText(r.kind, cell.value, c.currency, c.unit, true)))));
  const lay = $derived(layoutBars(cells.map((g) => g.map(({ cell }) => cell.value)), texts));
  const has = $derived(cells.some((g) => g.some(({ cell }) => cell.value !== null)));

  // 가로로 넘치면 처음 그릴 때 오른쪽 끝(가장 최근 기간)을 보인다 — 기간 묶음이 바뀌면(연간 ↔ 분기) 다시 끝으로. 폭이 맞으면 그대로(0).
  let scroller = $state<HTMLDivElement | null>(null);
  $effect(() => {
    void cols;
    const el = scroller;
    if (el) el.scrollLeft = el.scrollWidth;
  });
</script>

{#if has}
  <div class="legend" aria-hidden="true">
    {#each SERIES as s, i (s.key)}<span><i class="sw s{i}"></i>{s.label}</span>{/each}
  </div>
  <div class="scroll" bind:this={scroller}>
    <div
      class="plot"
      role="img"
      aria-label="기간별 매출 · 영업이익 · 순이익"
      style:--plot="{PLOT}px"
      style:--head="{lay.head}px"
      style:--foot="{lay.foot}px"
      style:--zero="{lay.zero}px"
      style:--bar="{BAR}px"
      style:--gap="{GAP}px"
    >
      <span class="axis" aria-hidden="true"></span>
      {#each cols as c, gi (c.key)}
        <div class="grp" class:last={gi === cols.length - 1}>
          <div class="bars">
            {#each cells[gi] as { r, cell }, si (r.key)}
              {@const tipText = `${c.label}${c.months ? ` · ${c.months}` : ''} ${r.label} ${cellText(r.kind, cell.value, c.currency, c.unit)}${cell.reason ? ` — ${cell.reason}` : ''}${cell.method ? ` · ${cell.method}` : ''}`}
              {@const b = lay.bars[gi][si]}
              <span class="slot" use:tip={tipText}>
                {#if b.top !== null}<span class="bar s{si}" class:minus={cell.value !== null && cell.value < 0} style:top="{lay.head + b.top}px" style:height="{b.height}px"></span>{/if}
              </span>
            {/each}
            {#each lay.labels[gi] as l, si (si)}
              <span class="val tnum" class:nil={cells[gi][si].cell.value === null} style:left="{l.x}px" style:top="{lay.head + l.y}px" aria-hidden="true">{texts[gi][si]}</span>
            {/each}
          </div>
          <span class="tick tnum" use:tip={[c.span, c.basis].filter(Boolean).join(' · ') || null}>{c.label}{#if c.months}<small>{c.months}</small>{/if}</span>
        </div>
      {/each}
    </div>
  </div>
{:else}
  <p class="none">매출 · 영업이익 · 순이익 값 없음</p>
{/if}

<style>
  .legend {
    display: flex;
    gap: 14px;
    margin-bottom: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .sw {
    width: 8px;
    height: 8px;
  }

  .s0 {
    background: var(--line2);
  }

  .s1 {
    background: var(--ink3);
  }

  .s2 {
    background: var(--ink);
  }

  .scroll {
    overflow-x: auto;
  }

  /* 묶음은 폭 전체로 벌어지고(사이 최소 28px — 옆 묶음 이름표와 안 겹침) 막대는 고정 폭. */
  .plot {
    position: relative;
    display: flex;
    justify-content: space-around;
    gap: 28px;
    width: max-content;
    min-width: 100%;
    padding: 0 16px;
  }

  /* 0 선 — 막대 영역 전체 폭. */
  .axis {
    position: absolute;
    left: 0;
    right: 0;
    top: calc(var(--head) + var(--zero));
    height: 1px;
    background: var(--line2);
  }

  .grp {
    display: grid;
    justify-items: center;
    gap: 8px;
  }

  .bars {
    position: relative;
    display: flex;
    gap: var(--gap);
    height: calc(var(--head) + var(--plot) + var(--foot));
  }

  .slot {
    position: relative;
    width: var(--bar);
  }

  .bar {
    position: absolute;
    left: 0;
    width: var(--bar);
  }

  .bar.minus {
    opacity: 0.7;
  }

  /* 값 = 막대 위 가로 글자(가운데 맞춤, 좌표는 earningsLayout). */
  .val {
    position: absolute;
    transform: translateX(-50%);
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    line-height: 13px;
    color: var(--ink2);
    white-space: nowrap;
    pointer-events: none;
  }

  .val.nil {
    color: var(--ink3);
  }

  .last .val:not(.nil) {
    color: var(--ink);
    font-weight: 600;
  }

  .tick {
    display: grid;
    justify-items: center;
    gap: 1px;
    font-size: var(--fs-12);
    line-height: 1.25;
    color: var(--ink2);
    white-space: nowrap;
  }

  .tick small {
    font-size: 11px;
    color: var(--ink3);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
