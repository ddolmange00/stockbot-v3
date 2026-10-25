<script lang="ts">
  /**
   * 종목정보 한눈 요약(2026-10-21 정보구조 v2 · 시안 V2StockInfo) — PC 넓은 화면을 3열로: 밸류 · 실적 추세 · 재무 체력 / 수급 요약 · 주주·배당 · 다음 일정.
   * 아래 하위 탭(실적·밸류 · 사업 · 수급·주주 · 섹터 · 공시·뉴스·일정 · 분석 리포트)이 자세한 표를 가진다 — 여기는 그 탭의 블록을 줄여 같은 서버 값으로.
   * 값은 서버 본문 그대로(재무 = `financials`, 수급 · 주주 = `flow`, 일정 = `consensus`) — 화면은 판정 · 비율을 만들지 않는다.
   * 2026-10-25(정민님 "깔끔하지만 있을 거는 다 있게"): 열린 하위 탭이 같은 블록을 전부 그리는 칸은 여기서 뺀다(같은 정보는 한 곳 —
   * 실적·밸류 탭 = 밸류 · 실적 추세 · 재무 체력, 수급·주주 탭 = 수급 요약 · 주주·배당, 공시·뉴스·일정 탭 = 다음 일정). 다른 탭에서는 그대로.
   */
  import type { Snippet } from 'svelte';
  import type { ConsensusBody, FinancialsBody, FlowBody } from '../../data/instrument';
  import { parseFinancialComparison } from '../../data/financialComparison';
  import { periodGroupKey } from './financialView';
  import { groupFor, quarterCols, rowsOf } from './financialsModel';
  import EarningsBars from './blocks/EarningsBars.svelte';
  import EarningsDateBlock from './blocks/EarningsDateBlock.svelte';
  import OwnershipBlock from './blocks/OwnershipBlock.svelte';
  import PiotroskiBlock from './blocks/PiotroskiBlock.svelte';
  import ValuationBlock from './blocks/ValuationBlock.svelte';
  import FlowDays from './FlowDays.svelte';

  let {
    market,
    fin,
    flow,
    cons,
    pending,
    hrefs,
    active = null,
  }: {
    market: 'KR' | 'US';
    fin: FinancialsBody | null;
    flow: FlowBody | null;
    cons: ConsensusBody | null;
    /** 본문을 받는 중 · 실패 · 빈 본문의 한 줄(부모의 bodyState). */
    pending: Snippet<[string]>;
    /** 칸 머리의 [자세히 →] — 하위 탭 주소. */
    hrefs: { fundamentals: string; ownership: string; news: string; book: string };
    /** 열린 하위 탭(절 id) — 그 탭이 같은 블록을 그리는 칸은 뺀다. */
    active?: string | null;
  } = $props();
  const shows = (card: 'val' | 'trend' | 'fin' | 'flow' | 'own' | 'next') =>
    !(
      (active === 'fundamentals' && (card === 'val' || card === 'trend' || card === 'fin')) ||
      (active === 'ownership' && (card === 'flow' || card === 'own')) ||
      (active === 'news' && card === 'next')
    );

  /** 실적 추세 = 최근 분기 매출 · 영업이익 · 순이익 막대(실적·밸류 탭과 같은 서버 기간 행 · 같은 그림). */
  const QUARTERS = 8;
  const trend = $derived.by(() => {
    if (!fin) return null;
    const all = rowsOf(fin.periods.value);
    const key = all[0] ? periodGroupKey(all[0]) : null;
    const rows = key === null ? [] : all.filter((p) => periodGroupKey(p) === key);
    let comparison = null;
    try {
      comparison = parseFinancialComparison(fin.comparison.value);
    } catch {
      comparison = null;
    }
    const group = groupFor(comparison, rows);
    const cols = quarterCols(rows, group, QUARTERS);
    return { rows, group, cols };
  });
</script>

<div class="ov" aria-label="한눈 요약">
  {#if shows('val')}
  <section class="z" aria-labelledby="ig-val">
    <div class="zh"><h3 id="ig-val">밸류</h3><a class="lk" href={hrefs.fundamentals}>실적·밸류 →</a></div>
    {#if fin}<ValuationBlock body={fin} {market} />{:else}{@render pending('재무')}{/if}
  </section>
  {/if}
  {#if shows('trend')}
  <section class="z" aria-labelledby="ig-trend">
    <div class="zh"><h3 id="ig-trend">실적 추세</h3><span class="m">분기 · 매출 · 영업이익 · 순이익</span></div>
    {#if trend && trend.cols.length}
      <EarningsBars cols={trend.cols} view="QUARTER" group={trend.group} />
    {:else if fin}
      <p class="none">분기 실적 기간 행 없음 — 서버 재무 본문에 분기 기간이 없음</p>
    {:else}
      {@render pending('재무')}
    {/if}
  </section>
  {/if}
  {#if shows('fin')}
  <section class="z" aria-labelledby="ig-fin">
    <div class="zh"><h3 id="ig-fin">재무 체력</h3><span class="m">피오트로스키 9항목</span></div>
    {#if fin}<PiotroskiBlock body={fin} rows={trend?.rows ?? []} />{:else}{@render pending('재무')}{/if}
  </section>
  {/if}
  {#if shows('flow')}
  <section class="z" aria-labelledby="ig-flow">
    <div class="zh"><h3 id="ig-flow">수급 요약</h3><a class="lk" href={hrefs.book}>장중 수급 →</a></div>
    {#if market === 'US'}
      <p class="none">미장 투자자별 일별 수급 — 원천 없음(FINRA 약관으로 정지)</p>
    {:else if flow}
      <FlowDays daily={flow.investor_daily ?? null} blank={flow.investor_blank_reason ?? null} />
    {:else}
      {@render pending('수급')}
    {/if}
  </section>
  {/if}
  {#if shows('own')}
  <section class="z" aria-labelledby="ig-own">
    <div class="zh"><h3 id="ig-own">주주·배당</h3><a class="lk" href={hrefs.ownership}>수급·주주 →</a></div>
    {#if flow}<OwnershipBlock body={flow} />{:else}{@render pending('주주')}{/if}
  </section>
  {/if}
  {#if shows('next')}
  <section class="z" aria-labelledby="ig-next">
    <div class="zh"><h3 id="ig-next">다음 일정</h3><a class="lk" href={hrefs.news}>공시·뉴스·일정 →</a></div>
    {#if cons}<EarningsDateBlock body={cons} />{:else}{@render pending('일정')}{/if}
  </section>
  {/if}
</div>

<style>
  .ov {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 0 32px;
    min-width: 0;
  }

  @media (max-width: 1280px) {
    .ov {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  @media (max-width: 760px) {
    .ov {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .z {
    min-width: 0;
    padding: 12px 0 16px;
    border-top: 1px solid var(--line);
  }

  .zh {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 6px;
  }

  h3 {
    margin: 0;
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .m {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lk {
    font-size: var(--fs-12);
    color: var(--ink2);
    text-decoration: none;
  }

  .lk:hover {
    color: var(--pt);
  }

  .none {
    font-size: var(--fs-14);
    color: var(--ink2);
  }
</style>
