<script lang="ts">
  /**
   * 실적 추이(정민님 10-19) — 기간마다 매출 · 영업이익 · 순이익 막대 셋을 붙여 한 묶음, 막대 위 값. 막대 폭은 고정(16px)이라 기간이 적어도
   * 화면 폭으로 늘어나지 않는다. 막대 높이는 이 차트 안 최대 절댓값 대비 배치일 뿐 값이 아니다(값은 이름표 · 툴팁, 서버 값 그대로).
   * 계열 구분 = 무채색 세 단(매출 흐림 → 순이익 진함). 음수는 0 선 아래로.
   */
  import { tip } from '../../../shell/tooltip.svelte';
  import type { FinancialGroup } from '../../../data/financialComparison';
  import { cellOf, cellText, STATEMENT_ROWS, type FinView, type PeriodCol } from '../financialsModel';

  let { cols, view, group }: { cols: readonly PeriodCol[]; view: FinView; group: FinancialGroup | null } = $props();

  const SERIES = STATEMENT_ROWS.filter((r) => r.key === 'revenue' || r.key === 'operating_profit' || r.key === 'net_income');
  /** 막대 폭 · 막대 사이 · 묶음 사이(px). */
  const BAR = 16;
  const GAP = 3;
  /** 그림 높이(막대 영역) · 위 이름표 자리(세운 글자). */
  const PLOT = 150;
  const HEAD = 54;

  const cells = $derived(cols.map((c) => SERIES.map((r) => ({ r, cell: cellOf(view, c, r, group) }))));
  const scale = $derived.by(() => {
    let pos = 0;
    let neg = 0;
    for (const g of cells) for (const { cell } of g) if (cell.value !== null) cell.value >= 0 ? (pos = Math.max(pos, cell.value)) : (neg = Math.max(neg, -cell.value));
    const total = pos + neg || 1;
    return { pos, neg, total, zero: (pos / total) * PLOT };
  });
  const has = $derived(cells.some((g) => g.some(({ cell }) => cell.value !== null)));
  const h = (v: number) => (Math.abs(v) / scale.total) * PLOT;
</script>

{#if has}
  <div class="legend" aria-hidden="true">
    {#each SERIES as s, i (s.key)}<span><i class="sw s{i}"></i>{s.label}</span>{/each}
  </div>
  <div class="scroll">
    <div class="plot" role="img" aria-label="기간별 매출 · 영업이익 · 순이익" style:--plot="{PLOT}px" style:--head="{HEAD}px" style:--zero="{scale.zero}px" style:--bar="{BAR}px" style:--gap="{GAP}px">
      <span class="axis" aria-hidden="true"></span>
      {#each cols as c, gi (c.key)}
        <div class="grp" class:last={gi === cols.length - 1}>
          <div class="bars">
            {#each cells[gi] as { r, cell }, si (r.key)}
              {@const tipText = `${c.label}${c.months ? ` · ${c.months}` : ''} ${r.label} ${cellText(r.kind, cell.value, c.currency, c.unit)}${cell.reason ? ` — ${cell.reason}` : ''}${cell.method ? ` · ${cell.method}` : ''}`}
              <span class="slot" use:tip={tipText}>
                {#if cell.value !== null}
                  {@const up = cell.value >= 0}
                  <span class="bar s{si}" class:minus={!up} style:height="{Math.max(1, h(cell.value))}px" style:top={up ? `${HEAD + scale.zero - h(cell.value)}px` : `${HEAD + scale.zero}px`}></span>
                  <span class="val tnum" class:minus={!up} style:top={up ? `${HEAD + scale.zero - h(cell.value) - 4}px` : `${HEAD + scale.zero + h(cell.value) + 4}px`}>{cellText(r.kind, cell.value, c.currency, c.unit, true)}</span>
                {:else}
                  <span class="nil" style:top="{HEAD + scale.zero - 14}px" aria-label="{r.label} 값 없음">—</span>
                {/if}
              </span>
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

  .plot {
    position: relative;
    display: flex;
    gap: 14px;
    width: max-content;
    min-width: 100%;
    padding: 0 4px;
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
    gap: 4px;
  }

  .bars {
    position: relative;
    display: flex;
    gap: var(--gap);
    height: calc(var(--head) + var(--plot));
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

  /* 값 = 막대 위에 세운 글자(막대 폭보다 길어 가로로는 옆 막대와 겹친다). */
  .val {
    position: absolute;
    left: 50%;
    font-family: var(--f-mono);
    font-size: 11px;
    line-height: 1;
    color: var(--ink2);
    white-space: nowrap;
    writing-mode: vertical-rl;
    transform: translateX(-50%) rotate(180deg);
    translate: 0 -100%;
  }

  .val.minus {
    transform: translateX(-50%) rotate(180deg);
    translate: 0 0;
  }

  .last .val {
    color: var(--ink);
    font-weight: 600;
  }

  .nil {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    font-size: 11px;
    color: var(--ink3);
  }

  .tick {
    display: grid;
    justify-items: center;
    font-size: var(--fs-12);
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
