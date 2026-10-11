<script lang="ts">
  /**
   * 수급·가격 탭(§5.4 · 2026-09-27 재구성) — 값이 있는 구획만 그린다. 값이 없는 구획은 구획마다 사유 문단을 반복하지 않고 탭 끝 한 줄
   * ("이 시장에 없는 항목 …"(미장) · "값 없는 항목 …"(국장)), 사유 전문은 이름 위 툴팁.
   * 지배구조(주요 주주 · 임원 거래 · 자사주 · 희석)는 행마다 읽는 한 줄 — 원천 접수 번호·보고서 규칙 칸은 "출처".
   */
  import type { Block, FlowBody } from '../../data/instrument';
  import { tip } from '../../shell/tooltip.svelte';
  import { commonObserve } from '../../widgets/state/observe';
  import Section from '../auto/Section.svelte';
  import BlockView from './BlockView.svelte';
  import FlowSummary from './FlowSummary.svelte';
  import InvestorFlowPanel from './InvestorFlowPanel.svelte';
  import SourceNote from './SourceNote.svelte';
  import { field, kstShort, numberText } from './view';

  let { body, market }: { body: FlowBody; market: 'KR' | 'US' } = $props();

  const BLOCKS: { key: keyof FlowBody; title: string }[] = [
    { key: 'short_interest', title: '공매도 잔고' },
    { key: 'short_flow', title: '공매도 거래' },
    { key: 'supply_snapshot', title: '투자자 순매수(최근일)' },
    { key: 'investor_flow', title: '투자자별 흐름(일별)' },
    { key: 'credit_balance', title: '신용잔고' },
    { key: 'institutional_ownership', title: '기관 보유' },
  ];

  const isEmpty = (b: Block) => b.value === null || (Array.isArray(b.value) && b.value.length === 0) || (typeof b.value === 'object' && b.value !== null && Object.keys(b.value).length === 0);
  const present = $derived(BLOCKS.filter((x) => !isEmpty(body[x.key] as Block)));
  /** 수급 요약에 보이는 구획이 모두 판단 권한 0(서버 `CONTEXT_ONLY`)일 때만 관측 표지 하나. */
  const observe = $derived(commonObserve(present.map((x) => (body[x.key] as Block).authority)));
  const absent = $derived([
    ...(market === 'US' || !body.investor_daily ? [{ title: '종목 투자자 순매수(일별)', reason: body.investor_blank_reason }] : []),
    ...BLOCKS.filter((x) => isEmpty(body[x.key] as Block)).map((x) => ({ title: x.title, reason: (body[x.key] as Block).blank_reason })),
    ...(isEmpty(body.governance) ? [{ title: '지배구조·자본거래', reason: body.governance.blank_reason }] : []),
  ]);

  const gov = $derived(body.governance.value && typeof body.governance.value === 'object' ? (body.governance.value as Record<string, unknown>) : null);
  const rows = (k: string): Record<string, unknown>[] => (Array.isArray(gov?.[k]) ? (gov[k] as unknown[]).filter((r): r is Record<string, unknown> => typeof r === 'object' && r !== null) : []);
  const holders = $derived(rows('major_holders'));
  const insiders = $derived(rows('insider_trades'));
  const treasury = $derived(rows('treasury_events'));
  const dilution = $derived(rows('dilution_events'));
  // 미장: 자사주 매입 실적·주당이익 분모 희석은 SEC companyfacts 집계(이사회 승인 공시 아님).
  const repurchases = $derived(rows('repurchase_periods'));
  const dilutionProxies = $derived(rows('dilution_proxies'));
  const usd = (v: unknown) => (typeof v === 'number' ? (v >= 1e8 ? `${(v / 1e8).toFixed(1)}억 달러` : `${numberText(v)}달러`) : null);
  const signed = (v: unknown) => (typeof v === 'number' ? `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}` : '—');
  const KIND: Record<string, string> = { DISPOSAL: '처분', ACQUISITION: '취득', RIGHTS_OFFERING: '유상증자', CONVERTIBLE_BOND: '전환사채', BOND_WITH_WARRANT: '신주인수권부사채', EXCHANGEABLE_BOND: '교환사채' };
</script>

<div class="stack">
  <Section id="flow-summary" title="수급 요약" {observe}>
    <FlowSummary {body} {market} />
  </Section>

  {#if gov && (holders.length || insiders.length || treasury.length || dilution.length || repurchases.length || dilutionProxies.length)}
    <Section id="gov" title="지분 · 자본거래">
      {#if holders.length}
        <h3>주요 주주 신고</h3>
        <ul class="ln">
          {#each holders.slice(0, 8) as h, i (i)}
            <li>
              <span class="d tnum">{field(h, 'filed_date') ?? '—'}</span>
              <span class="who">{field(h, 'reporter') ?? '—'}</span>
              <b class="tnum">{typeof field(h, 'holding_pct') === 'number' ? `${field(h, 'holding_pct')}%` : '—'}</b>
              {#if typeof field(h, 'holding_pct_change') === 'number'}<span class="tnum dim">({signed(field(h, 'holding_pct_change'))}%p)</span>{/if}
              <span class="tnum dim">{typeof field(h, 'shares') === 'number' ? `${numberText(field(h, 'shares'))}주` : ''}</span>
              {#if field(h, 'reason')}<span class="dim">{field(h, 'reason')}</span>{/if}
            </li>
          {/each}
        </ul>
        {#if holders.length > 8}<p class="dim">외 {holders.length - 8}건</p>{/if}
      {/if}
      {#if insiders.length}
        <h3>임원·주요주주 거래</h3>
        <ul class="ln">
          {#each insiders.slice(0, 8) as t, i (i)}
            <li>
              <span class="d tnum">{field(t, 'filed_date') ?? '—'}</span>
              <span class="who">{field(t, 'reporter') ?? '—'}{#if field(t, 'officer_role')} <span class="dim">{String(field(t, 'officer_role')).replace(/\n/g, ' ')}</span>{/if}</span>
              <b class="tnum" class:up={Number(field(t, 'shares_change')) > 0} class:down={Number(field(t, 'shares_change')) < 0}>{signed(field(t, 'shares_change'))}주</b>
              {#if typeof field(t, 'shares_after') === 'number'}<span class="tnum dim">보유 {numberText(field(t, 'shares_after'))}주</span>{/if}
            </li>
          {/each}
        </ul>
        {#if insiders.length > 8}<p class="dim">외 {insiders.length - 8}건</p>{/if}
      {/if}
      {#if treasury.length}
        <h3>자사주</h3>
        <ul class="ln">
          {#each treasury.slice(0, 8) as t, i (i)}
            <li>
              <span class="d tnum">{field(t, 'filed_date') ?? '—'}</span>
              <span class="who">{KIND[String(field(t, 'kind'))] ?? field(t, 'kind')}</span>
              <b class="tnum">{typeof field(t, 'common_shares') === 'number' ? `${numberText(field(t, 'common_shares'))}주` : '—'}</b>
              {#if field(t, 'purpose')}<span class="dim">{field(t, 'purpose')}</span>{/if}
            </li>
          {/each}
        </ul>
        {#if treasury.length > 8}<p class="dim">외 {treasury.length - 8}건</p>{/if}
      {/if}
      {#if repurchases.length}
        <h3>자사주 매입 실적</h3>
        <ul class="ln">
          {#each repurchases.slice(0, 8) as t, i (i)}
            <li>
              <span class="d tnum">{field(t, 'period_start') ?? '—'} ~ {field(t, 'period_end') ?? '—'}</span>
              <b class="tnum">{usd(field(t, 'amount')) ?? (typeof field(t, 'shares') === 'number' ? `${numberText(field(t, 'shares'))}주` : '—')}</b>
              {#if usd(field(t, 'amount')) && typeof field(t, 'shares') === 'number'}<span class="tnum dim">{numberText(field(t, 'shares'))}주</span>{/if}
              <span class="dim">제출 {field(t, 'filed_date') ?? '—'}</span>
            </li>
          {/each}
        </ul>
        {#if repurchases.length > 8}<p class="dim">외 {repurchases.length - 8}건</p>{/if}
      {/if}
      {#if dilutionProxies.length}
        <h3>주당이익 희석</h3>
        <ul class="ln">
          {#each dilutionProxies.slice(0, 8) as t, i (i)}
            <li>
              <span class="d tnum">{field(t, 'period_start') ?? '—'} ~ {field(t, 'period_end') ?? '—'}</span>
              <b class="tnum">{typeof field(t, 'dilution_pct') === 'number' ? `${(field(t, 'dilution_pct') as number).toFixed(2)}%` : '—'}</b>
              {#if typeof field(t, 'incremental_dilutive_shares') === 'number'}<span class="tnum dim">희석 주식 {numberText(field(t, 'incremental_dilutive_shares'))}주</span>{/if}
              <span class="dim">제출 {field(t, 'filed_date') ?? '—'}</span>
            </li>
          {/each}
        </ul>
        {#if dilutionProxies.length > 8}<p class="dim">외 {dilutionProxies.length - 8}건</p>{/if}
      {/if}
      {#if dilution.length}
        <h3>희석(증자·메자닌)</h3>
        <ul class="ln">
          {#each dilution as t, i (i)}
            <li>
              <span class="d tnum">{field(t, 'filed_date') ?? '—'}</span>
              <span class="who">{KIND[String(field(t, 'kind'))] ?? field(t, 'kind')}{#if field(t, 'issue_method')} <span class="dim">{field(t, 'issue_method')}</span>{/if}</span>
              <b class="tnum">{typeof field(t, 'new_shares') === 'number' ? `${numberText(field(t, 'new_shares'))}주` : '—'}</b>
              {#if typeof field(t, 'shares_vs_total_pct') === 'number'}<span class="tnum dim">발행주식 대비 {(field(t, 'shares_vs_total_pct') as number).toFixed(1)}%</span>{/if}
              {#if field(t, 'refix') === true}<span class="warn">리픽싱</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      <p class="dim">
        <SourceNote
          lines={[
            body.governance.as_of ? `기준 ${kstShort(body.governance.as_of)}` : null,
            typeof gov.window_start === 'string' ? `조회 ${gov.window_start} ~ ${gov.window_end ?? '—'}` : null,
            Array.isArray(gov.sources) ? `원천 ${(gov.sources as string[]).join(', ')}` : null,
          ]}
        />
      </p>
    </Section>
  {/if}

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
      {#each absent as a, i (a.title)}{i ? ' · ' : ' '}<span class="nm" use:tip={a.reason}>{a.title}</span>{/each}
    </p>
  {/if}
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  h3 {
    margin-top: 10px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .ln {
    display: grid;
  }

  .ln li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .d {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .who .dim {
    margin-left: 4px;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .warn {
    font-size: var(--fs-12);
    color: var(--warn);
  }

  .raw {
    display: grid;
    gap: var(--sp-16);
    border-top: 1px solid var(--line);
    padding-top: 8px;
    min-width: 0;
  }

  .raw > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .absent {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .nm {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }
</style>
