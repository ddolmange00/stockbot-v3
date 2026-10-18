<script lang="ts">
  /**
   * ETF 구성(plan/UI.md §26.3) — 심볼 마스터가 ETF · ETP 로 적은 종목에만 있는 절: "이 ETF 는 무엇을 얼마나 들고 있고, 직전 보고보다
   * 무엇을 늘리고 줄였나 — 다른 ETF 와는 얼마나 겹치나". 원천 = `ui.nport_fund.v1`(8f nport_models) 그대로 — 비중은 N-PORT 원문의 순자산
   * 대비 %, 상태 · 상위 합 · 크게 움직인 종목은 서버 값. 보고는 분기 셋째 달 기준이라 서버의 지연 문장을 머리에. 국장 ETF 는 원천(KIS ETF
   * 구성종목)이 들어오기 전 공백. 이 ETF 를 든 펀드는 주주·지배구조 절(§26.1)이 그린다.
   */
  import type { FundHolding, FundViewEnvelope } from '../../../data/nport';
  import { exactValue } from '../../../data/nport';
  import type { FetchError } from '../../../data/protocol';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { measuredWhy, missingWhy, nsStamp, pctText, sharesText, statusTone, statusWord, tipOf, usdText } from '../nportView';
  import FundOverlap from './FundOverlap.svelte';

  let {
    market,
    symbol,
    env,
    error,
    pending,
    since,
    onretry,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    env: FundViewEnvelope | null;
    error: FetchError | null;
    pending: boolean;
    since: number | null;
    onretry: () => void;
  } = $props();

  const d = $derived(env?.data ?? null);
  const why = $derived(d?.missing ? missingWhy(d.missing) : null);

  /** 보유의 잔고 — 주식 수(NS)는 '주', 그 밖 단위는 단위 말. */
  function holdText(h: FundHolding): string {
    if (h.unit === 'NS') return sharesText(h.shares);
    const v = exactValue(h.shares);
    return v === null ? '—' : `${v.toLocaleString('en-US', { maximumFractionDigits: 2 })} ${say('nportUnit', h.unit ?? '', '단위 미기재')}`;
  }

  function weightChange(h: FundHolding): string {
    const prev = h.weight_pct_previous ? pctText(h.weight_pct_previous) : '없음';
    return `${prev} → ${exactValue(h.weight_pct) === null ? '없음' : pctText(h.weight_pct)}`;
  }

  /** 비중 변화의 '없음' 쪽 까닭(직전 없음 · 지금 없음 — 서버 문장). */
  function weightChangeWhy(h: FundHolding): string | null {
    return tipOf(h.weight_pct_previous_blank_reason, h.weight_pct_blank_reason);
  }
</script>

{#snippet holdingName(h: FundHolding)}
  {#if h.ticker}
    <a href={router.href(analysisPath(market, h.ticker))}>{h.issuer_name ?? h.ticker}</a> <span class="mono dim">{h.ticker}</span>
  {:else}
    <!-- 티커 없는 까닭: 주식 아닌 자산(채권 …)과 식별자 미해석은 서버가 다른 문장으로 준다. -->
    <span use:tip={tipOf(h.key, h.ticker_blank_reason, h.issuer_name_blank_reason)}>{h.issuer_name ?? '이름 없는 발행사'}</span>
  {/if}
{/snippet}

<div class="fc">
  {#if market === 'KR'}
    <ContractGap field="ETF 구성" reason="국장 ETF 구성 — KIS ETF 구성종목 수집 전(구성 비중은 평가액 기준 PDF 로 싣는다)" compact />
  {:else if error && !env}
    <ErrorState {error} {pending} {onretry} />
  {:else if !d}
    <SkLines lines={5} label="ETF 구성" {since} />
  {:else}
    <p class="lag dim">{d.lag}</p>
    {#if why}
      <p class="dim" use:tip={why.tip}>구성 없음 — {why.text}</p>
    {/if}
    {#if d.report}
      {@const r = d.report}
      {@const na = r.net_assets_usd}
      {@const naWhy = measuredWhy(na)}
      <p class="line">
        <b>{d.holder_name ?? d.ticker ?? symbol}</b>
        <span class="dim" use:tip={`제출 ${r.filing_date ?? r.filing_date_blank_reason ?? '날짜 없음'} · 공개 ${nsStamp(r.available_at_ns)} · 접수번호 ${r.accession}`}>{r.report_date} 보고</span>
        · 순자산 {#if na.value}{usdText({ raw: na.value.raw, scale: na.value.scale, n: 1 })}{:else}<span class="dim" use:tip={naWhy?.tip ?? null}>—</span>{/if}
        · 보유 {d.holdings_n.toLocaleString('ko-KR')}종목
        · 상위 {d.top.length} 비중 합 <b>{pctText(d.top_weight_sum_pct)}</b>
        {#if d.previous_report}<span class="dim"> · 직전 보고 {d.previous_report.report_date}</span>{:else}<span class="dim" use:tip={d.previous_report_blank_reason}> · 직전 보고 없음</span>{/if}
      </p>
      <p class="line">
        직전 보고 대비 —
        <span class="up">새로 {d.changes.new}</span> · <span class="up">늘림 {d.changes.added}</span> · <span class="down">줄임 {d.changes.cut}</span> · 그대로 {d.changes.unchanged} · <span class="down">빠짐 {d.changes.exited}</span>{#if d.changes.first_seen} · <span class="dim" use:tip={'레이크에 이 펀드의 직전 보고가 없음'}>처음 보임 {d.changes.first_seen}</span>{/if}
      </p>

      <div class="tbl-wrap">
        <table class="tbl">
          <thead>
            <tr><th>보유 종목</th><th class="num">비중</th><th class="num">직전 비중</th><th>직전 대비</th><th class="num">평가액</th><th class="num">잔고</th><th>자산</th></tr>
          </thead>
          <tbody>
            {#each d.top as h (h.key)}
              {@const tone = statusTone(h.status)}
              <tr>
                <td class="who">{@render holdingName(h)}</td>
                <td class="num tnum" use:tip={h.weight_pct_blank_reason}><b>{pctText(h.weight_pct)}</b></td>
                <td class="num tnum dim" use:tip={h.weight_pct_previous_blank_reason}>{h.weight_pct_previous ? pctText(h.weight_pct_previous) : '—'}</td>
                <td class:up={tone === 'up'} class:down={tone === 'down'}>{statusWord(h.status)}</td>
                <td class="num tnum">{usdText(h.value_usd)}</td>
                <td class="num tnum">{holdText(h)}</td>
                <td class="dim" use:tip={h.asset_cat ?? h.asset_cat_blank_reason}>{h.asset_cat ? say('nportAssetCat', h.asset_cat, '분류 사전에 없음') : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      {#if d.movers.length}
        <h4>비중이 크게 움직인 종목 <span class="dim">— 직전 보고 대비, 빠진 종목 포함</span></h4>
        <ul class="movers">
          {#each d.movers as h (h.key)}
            {@const tone = statusTone(h.status)}
            <li>
              {@render holdingName(h)}
              <span class="tnum" use:tip={weightChangeWhy(h)}>{weightChange(h)}</span>
              <span class:up={tone === 'up'} class:down={tone === 'down'}>{statusWord(h.status)}</span>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}
    {#if market === 'US' && !(d.missing?.missing === 'NOT_A_FUND')}
      <FundOverlap market="US" {symbol} />
    {/if}
  {/if}
</div>

<style>
  .fc {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  p {
    margin: 0;
  }

  .line {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  b {
    font-weight: 600;
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  h4 {
    margin: 4px 0 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .tbl-wrap {
    overflow-x: auto;
    min-width: 0;
  }

  .tbl {
    border-collapse: collapse;
    font-size: var(--fs-13);
    width: 100%;
  }

  .tbl th,
  .tbl td {
    padding: 4px 12px 4px 0;
    border-bottom: 1px solid var(--line);
    text-align: left;
    vertical-align: baseline;
  }

  .tbl th {
    font-weight: 400;
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .num {
    text-align: right;
  }

  .tnum {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .who {
    min-width: 12ch;
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
  }

  .movers {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .movers li {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    padding: 2px 0;
    border-bottom: 1px solid var(--line);
  }
</style>
