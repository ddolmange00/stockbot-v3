<script lang="ts">
  /**
   * 주주환원 · 지배구조(2026-10-14 개편 — 옛 수급·가격 탭의 지분·자본거래 앞부분) — 주요 주주 신고 · 임원·주요주주 거래 · 자사주 · 자사주 매입
   * 실적(미장 SEC 집계). 행마다 읽는 한 줄 — 원천 접수 번호·보고서 규칙 칸은 출처 표지. 값은 서버 `flow.governance` 그대로.
   * 관계·섹터 탭에 있던 주요 주주 원문 표는 같은 공시라 지웠다(정본 한 곳 — 원문 열은 근거 절의 원천 값).
   */
  import type { FlowBody } from '../../../data/instrument';
  import SourceNote from '../SourceNote.svelte';
  import { field, kstShort, numberText } from '../view';

  let { body }: { body: FlowBody } = $props();

  const gov = $derived(body.governance.value && typeof body.governance.value === 'object' ? (body.governance.value as Record<string, unknown>) : null);
  const rows = (k: string): Record<string, unknown>[] => (Array.isArray(gov?.[k]) ? (gov[k] as unknown[]).filter((r): r is Record<string, unknown> => typeof r === 'object' && r !== null) : []);
  const usd = (v: unknown) => (typeof v === 'number' ? (v >= 1e8 ? `${(v / 1e8).toFixed(1)}억 달러` : `${numberText(v)}달러`) : null);
  const signed = (v: unknown) => (typeof v === 'number' ? `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}` : '—');
  const KIND: Record<string, string> = { DISPOSAL: '처분', ACQUISITION: '취득', RIGHTS_OFFERING: '유상증자', CONVERTIBLE_BOND: '전환사채', BOND_WITH_WARRANT: '신주인수권부사채', EXCHANGEABLE_BOND: '교환사채' };
  const holders = $derived(rows('major_holders'));
  const insiders = $derived(rows('insider_trades'));
  const treasury = $derived(rows('treasury_events'));
  const repurchases = $derived(rows('repurchase_periods'));
</script>

{#if gov && (holders.length || insiders.length || treasury.length || repurchases.length)}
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
  <p class="dim">
    <SourceNote
      lines={[
        body.governance.as_of ? `기준 ${kstShort(body.governance.as_of)}` : null,
        typeof gov.window_start === 'string' ? `조회 ${gov.window_start} ~ ${gov.window_end ?? '—'}` : null,
        Array.isArray(gov.sources) ? `원천 ${(gov.sources as string[]).join(', ')}` : null,
      ]}
    />
  </p>
{:else}
  <p class="dim">지분·자본거래 공시 없음{body.governance.blank_reason ? ` — ${body.governance.blank_reason}` : ''}</p>
{/if}

<style>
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
</style>
