<script lang="ts">
  /**
   * 종목정보 한눈 요약(2026-10-21 정보구조 v2 · 시안 V2StockInfo) — PC 넓은 화면을 3열로: 밸류 · 실적 추세 · 재무 체력 / 수급 요약 · 주주·배당 · 다음 일정.
   * 아래 하위 탭(실적·밸류 · 사업 · 수급·주주 · 섹터 · 공시·뉴스·일정 · 분석 리포트)이 자세한 표를 가진다 — 여기는 그 탭의 블록을 줄여 같은 서버 값으로.
   * 값은 서버 본문 그대로(재무 = `financials`, 수급 · 주주 = `flow`, 일정 = `consensus`) — 화면은 판정 · 비율을 만들지 않는다.
   * 2026-10-25(정민님 "똑같은 정보가 계속 나와"): 분석 리포트 탭에만 선다 — 다른 하위 탭 위에 서서 그 탭의 블록을 되풀이하지 않는다.
   * 분석 리포트 탭의 지표 판정 표가 PER · PBR · 피오트로스키를 그리면 밸류 · 재무 체력 칸은 뺀다(표가 없으면 그대로 — 값이 사라지지 않게).
   * 폰(≤ 760px, 정민님 10-26): 실적 추세 막대 · 밸류 · 다음 일정은 그대로(짧다), 재무 체력 · 수급 요약 · 주주·배당은 한 행씩(`PhoneRow` —
   * 이름 | 머리 값, 회색 줄 = 요약) → 누르면 아래 시트에 데스크 칸과 같은 블록과 그 하위 탭으로 가는 줄.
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
  import Sheet from '../../shell/Sheet.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';

  let {
    market,
    fin,
    flow,
    cons,
    pending,
    hrefs,
    judged = false,
  }: {
    market: 'KR' | 'US';
    fin: FinancialsBody | null;
    flow: FlowBody | null;
    cons: ConsensusBody | null;
    /** 본문을 받는 중 · 실패 · 빈 본문의 한 줄(부모의 bodyState). */
    pending: Snippet<[string]>;
    /** 칸 머리의 [자세히 →] — 하위 탭 주소. */
    hrefs: { fundamentals: string; ownership: string; news: string; book: string };
    /** 같은 탭의 지표 판정 표가 그려지는가(머리 응답 `metric_evaluations`) — 그러면 밸류 · 재무 체력 칸은 뺀다. */
    judged?: boolean;
  } = $props();
  const shows = (card: 'val' | 'trend' | 'fin' | 'flow' | 'own' | 'next') => !(judged && (card === 'val' || card === 'fin'));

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

  const phone = $derived(viewport.narrow);
  type Card = 'fin' | 'flow' | 'own';
  let card = $state<Card | null>(null);
  let cardOpen = $state(false);
  function openCard(c: Card) {
    card = c;
    cardOpen = true;
  }
  const sn = new Intl.NumberFormat('ko-KR', { signDisplay: 'exceptZero', maximumFractionDigits: 0 });
  /** 수급 요약 행 — 마지막 거래일 외국인(큰 값) · 기관 · 개인(서버 값, 단위만 억). */
  const flowRow = $derived.by(() => {
    const daily = flow?.investor_daily ?? null;
    const rows = (daily?.rows ?? []).filter((r) => r.date).sort((a, b) => (a.date! < b.date! ? -1 : 1));
    const last = rows.at(-1);
    if (!last) return { value: null, tone: null, line: flow?.investor_blank_reason ?? '종목 투자자 수급 없음', note: null };
    const unit = daily?.value_unit === 'KRW' ? 1e8 : 1;
    const u = daily?.value_unit === 'KRW' ? '억' : daily?.value_unit ? ` ${daily.value_unit}` : '';
    const sv = (v: number | null) => (v === null ? '—' : `${sn.format(Math.round(v / unit))}${u}`);
    const f = last.foreign_net_value;
    return {
      value: sv(f),
      tone: f === null || f === 0 ? null : f > 0 ? ('up' as const) : ('down' as const),
      line: `기관 ${sv(last.institution_net_value)} · 개인 ${sv(last.individual_net_value)} · ${last.date!.slice(5).replace('-', '.')}`,
      note: '외국인',
    };
  });
  /** 주주·배당 행 — 공시 건수(서버 행 수)와 맨 위 주요 주주. */
  const ownRow = $derived.by(() => {
    const gov = flow?.governance.value && typeof flow.governance.value === 'object' ? (flow.governance.value as Record<string, unknown>) : null;
    const n = (k: string) => (Array.isArray(gov?.[k]) ? (gov[k] as unknown[]).length : 0);
    const top = Array.isArray(gov?.major_holders) ? ((gov.major_holders as Record<string, unknown>[])[0] ?? null) : null;
    const parts = [n('major_holders') && `주요 주주 신고 ${n('major_holders')}건`, n('insider_trades') && `임원 거래 ${n('insider_trades')}건`, n('treasury_events') && `자사주 ${n('treasury_events')}건`].filter(Boolean);
    return {
      line: parts.length ? parts.join(' · ') : (flow?.governance.blank_reason ?? '지분·자본거래 공시 없음'),
      value: top && typeof top.holding_pct === 'number' ? `${top.holding_pct}%` : null,
      note: top && typeof top.reporter === 'string' ? top.reporter : null,
    };
  });
  const pio = $derived.by(() => {
    const v = fin?.piotroski.value;
    if (!v || typeof v !== 'object') return null;
    const o = v as Record<string, unknown>;
    return typeof o.f_score === 'number' ? { score: o.f_score, coverage: typeof o.coverage === 'number' ? o.coverage : null } : null;
  });
</script>

{#snippet cardHead()}<h3 class="sh">{card === 'fin' ? '재무 체력 · 피오트로스키 9항목' : card === 'flow' ? '수급 요약' : '주주·배당'}</h3>{/snippet}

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
  {#if shows('fin') && phone}
    <PhoneRow title="재무 체력" line={pio?.coverage !== null && pio?.coverage !== undefined ? `피오트로스키 · 관측 ${pio.coverage}/9` : '피오트로스키 9항목'} value={pio ? `${pio.score}/9` : null} label="재무 체력 자세히" onopen={() => openCard('fin')} />
  {:else if shows('fin')}
  <section class="z" aria-labelledby="ig-fin">
    <div class="zh"><h3 id="ig-fin">재무 체력</h3><span class="m">피오트로스키 9항목</span></div>
    {#if fin}<PiotroskiBlock body={fin} rows={trend?.rows ?? []} />{:else}{@render pending('재무')}{/if}
  </section>
  {/if}
  {#if shows('flow') && phone}
    {#if market === 'US'}
      <PhoneRow title="수급 요약" line="미장 투자자별 일별 수급 — 원천 없음(FINRA 약관으로 정지)" />
    {:else}
      <PhoneRow title="수급 요약" line={flow ? flowRow.line : '받는 중'} value={flow ? flowRow.value : null} valueTone={flowRow.tone} note={flow ? flowRow.note : null} label="수급 요약 자세히" onopen={() => openCard('flow')} />
    {/if}
  {:else if shows('flow')}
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
  {#if shows('own') && phone}
    <PhoneRow title="주주·배당" line={flow ? ownRow.line : '받는 중'} value={flow ? ownRow.value : null} note={flow ? ownRow.note : null} label="주주·배당 자세히" onopen={() => openCard('own')} />
  {:else if shows('own')}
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

{#if phone && card}
  <Sheet open={cardOpen} onclose={() => (cardOpen = false)} label={card === 'fin' ? '재무 체력' : card === 'flow' ? '수급 요약' : '주주·배당'} head={cardHead}>
    <div class="sb">
      {#if card === 'fin'}
        {#if fin}<PiotroskiBlock body={fin} rows={trend?.rows ?? []} />{:else}{@render pending('재무')}{/if}
        <a class="go" href={hrefs.fundamentals} onclick={() => (cardOpen = false)}>실적·밸류 탭에서 보기</a>
      {:else if card === 'flow'}
        {#if flow}<FlowDays daily={flow.investor_daily ?? null} blank={flow.investor_blank_reason ?? null} />{:else}{@render pending('수급')}{/if}
        <a class="go" href={hrefs.book} onclick={() => (cardOpen = false)}>장중 수급 보기</a>
      {:else}
        {#if flow}<OwnershipBlock body={flow} />{:else}{@render pending('주주')}{/if}
        <a class="go" href={hrefs.ownership} onclick={() => (cardOpen = false)}>수급·주주 탭에서 보기</a>
      {/if}
    </div>
  </Sheet>
{/if}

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

  .sh {
    margin: 0;
    padding: 0 4px 4px;
    font-size: 17px;
    font-weight: 700;
    color: var(--ink);
  }

  .sb {
    display: grid;
    gap: 8px;
    padding: 0 16px 24px;
    min-width: 0;
  }

  .go {
    display: flex;
    align-items: center;
    min-height: 48px;
    border-top: 1px solid var(--line);
    font-size: 15px;
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .ov {
      border-bottom: 1px solid var(--line);
    }

    h3 {
      font-size: 16px;
    }

    .m,
    .lk {
      font-size: 13px;
    }

    .lk {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
    }
  }
</style>
