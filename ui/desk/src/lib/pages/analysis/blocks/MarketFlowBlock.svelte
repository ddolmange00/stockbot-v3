<script lang="ts">
  /**
   * 수급(수급·시장 절 · 2026-10-14 개편 — 옛 수급·가격 탭의 수급 요약 · 원천 값 표) — 요약 한 묶음과 공매도·대차·신용 추이, 원천 값 표는 근거 절이
   * 아니라 여기 접어 둔다(같은 숫자의 원문). 값이 없는 구획은 끝 한 줄("이 시장에 없는 항목"(미장) · "값 없는 항목"(국장)), 사유 전문은 이름 툴팁.
   */
  import type { Block, FlowBody } from '../../../data/instrument';
  import type { StockHoldersEnvelope } from '../../../data/nport';
  import type { FetchError } from '../../../data/protocol';
  import { tip } from '../../../shell/tooltip.svelte';
  import BlockView from '../BlockView.svelte';
  import FlowSummary from '../FlowSummary.svelte';
  import { plainWords } from '../plainWords';
  import { viewport } from '../../../shell/viewport.svelte';
  import InvestorFlowPanel from '../InvestorFlowPanel.svelte';

  let {
    body,
    market,
    funds = null,
    onfunds,
  }: {
    body: FlowBody;
    market: 'KR' | 'US';
    /** 펀드 · ETF 보유(N-PORT) 응답 상태 — 주주 절과 같은 요청(§26.2). */
    funds?: { env: StockHoldersEnvelope | null; error: FetchError | null; pending: boolean } | null;
    /** 그 줄을 누르면 주주 절의 펀드 보유 블록으로. */
    onfunds?: () => void;
  } = $props();

  const BLOCKS: { key: keyof FlowBody; title: string }[] = [
    { key: 'short_interest', title: '공매도 잔고' },
    { key: 'short_flow', title: '공매도 거래' },
    { key: 'supply_snapshot', title: '투자자 순매수(최근일)' },
    { key: 'investor_flow', title: '투자자별 흐름(일별)' },
    { key: 'credit_balance', title: '신용잔고' },
    { key: 'institutional_ownership', title: '기관 보유' },
  ];

  /** 국장에만 있는 수급 구획(투자자 유형별 · 신용) — 미장이면 비어 있는 것이 당연해 '없는 항목'에도 적지 않는다(정민님 10-19). */
  const KR_ONLY: ReadonlySet<keyof FlowBody> = new Set(['supply_snapshot', 'investor_flow', 'credit_balance']);
  const isEmpty = (b: Block) => b.value === null || (Array.isArray(b.value) && b.value.length === 0) || (typeof b.value === 'object' && b.value !== null && Object.keys(b.value).length === 0);
  const present = $derived(BLOCKS.filter((x) => !isEmpty(body[x.key] as Block)));
  const absent = $derived([
    ...(market === 'KR' && !body.investor_daily ? [{ title: '종목 투자자 순매수(일별)', reason: body.investor_blank_reason }] : []),
    ...BLOCKS.filter((x) => isEmpty(body[x.key] as Block) && !(market === 'US' && KR_ONLY.has(x.key))).map((x) => ({ title: x.title, reason: (body[x.key] as Block).blank_reason })),
    ...(isEmpty(body.governance) ? [{ title: '지배구조·자본거래', reason: body.governance.blank_reason }] : []),
  ]);

</script>

<FlowSummary {body} {market} {funds} {onfunds} />

{#if present.length || (market === 'KR' && body.investor_daily)}
  <details class="raw">
    <summary>원천 값 표 — {[...(market === 'KR' && body.investor_daily ? ['투자자 순매수(일별)'] : []), ...present.map((x) => x.title)].join(' · ')}</summary>
    {#if market === 'KR' && body.investor_daily}
      <InvestorFlowPanel {body} />
    {/if}
    {#each present as x (x.key)}
      <BlockView block={body[x.key] as Block} title={x.title} />
    {/each}
  </details>
{/if}

{#if absent.length}
  <p class="absent">
    {market === 'US' ? '이 시장에 없는 항목' : '값 없는 항목'}:
    {#each absent as a, i (a.title)}{i ? ' · ' : ' '}<span class="nm" use:tip={a.reason ? plainWords(a.reason, viewport.narrow).text : null}>{a.title}</span>{/each}
  </p>
{/if}

<style>
  .raw {
    display: grid;
    gap: var(--sp-16);
    border-top: 1px solid var(--line);
    padding-top: 8px;
    margin-top: 12px;
    min-width: 0;
  }

  .raw > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .absent {
    margin-top: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .nm {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .raw > summary {
      min-height: 44px;
      display: flex;
      align-items: center;
      font-size: 14px;
    }

    .absent {
      font-size: 13px;
      line-height: 1.6;
    }
  }
</style>
