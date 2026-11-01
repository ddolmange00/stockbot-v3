<script lang="ts">
  /**
   * 종목분석 › 호가·체결(2026-10-21 정보구조 v2 · 시안 V2StockBook) — 윗줄: 10단 호가(국장 — 미장은 수집기가 주는 최우선 1단) · 시세,
   * 아랫줄: 장중 수급(외국계 창구 · 프로그램 · 체결강도 · 대량체결 · 잔량 변화 — `ui.instrument_flow_intraday.v1`) · 투자자 일별 · 프로그램 매매.
   * 값은 수집기 · 서버 그대로. 시안의 칸 중 계약에 없는 것(상 · 하한가, 전 체결 틱 목록, 프로그램 차익/비차익, 거래 비중, 회전율 · 전일 같은 시각 대비)은
   * 그 자리에 까닭을 적는다(빈칸 · 대시 금지).
   * 폰(≤ 760px, 정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다"): 10단 호가가 본 화면 — 시세 · 투자자 일별 · 프로그램 매매는
   * 한 행씩(누르면 아래 시트에 데스크와 같은 내용), 장중 수급은 요약 줄 + 블록마다 한 행(FlowIntradayPanel). 시세가 없을 때 같은 사유를
   * 여덟 줄에 되풀이하지 않고 한 번만.
   */
  import type { Bar, InvestorDaily } from '../../data/instrument';
  import type { FlowIntradayEnvelope } from '../../data/flowIntraday';
  import type { LiveMessage } from '../../data/live';
  import type { FetchError } from '../../data/protocol';
  import { kstHm } from '../../format';
  import { now } from '../../now.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { headClause } from '../../blank';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { krw100m } from '../brief/view';
  import FlowDays from './FlowDays.svelte';
  import FlowIntradayPanel from './FlowIntradayPanel.svelte';
  import OrderBookPanel from './OrderBookPanel.svelte';
  import { priceText } from './view';

  let {
    live,
    market,
    flowEnv,
    flowError,
    flowPending,
    onflowretry,
    daily = null,
    dailyBlank = null,
    lastBar = null,
  }: {
    live: LiveMessage | null;
    market: 'KR' | 'US';
    flowEnv: FlowIntradayEnvelope | null;
    flowError: FetchError | null;
    flowPending: boolean;
    onflowretry: () => void;
    /** 투자자 일별(수급 본문 `investor_daily`) — 국장만. */
    daily?: InvestorDaily | null;
    dailyBlank?: string | null;
    /** 마지막 일봉(거래대금 — 수집기 시세에 거래대금 칸이 없어 오늘 봉이 적재됐을 때만). */
    lastBar?: Bar | null;
  } = $props();

  const q = $derived(live?.quote ?? null);
  const flow = $derived(flowEnv?.data ?? null);
  const n = new Intl.NumberFormat('ko-KR');
  const sn = new Intl.NumberFormat('ko-KR', { signDisplay: 'exceptZero' });
  const totals = $derived(q && q.total_bid_size !== null && q.total_ask_size !== null ? { bid: q.total_bid_size, ask: q.total_ask_size } : null);
  const tone = (v: string | null) => {
    const p = Number(v);
    const pc = Number(q?.prev_close);
    if (v === null || !Number.isFinite(p) || !Number.isFinite(pc)) return '';
    return p > pc ? 'up' : p < pc ? 'down' : '';
  };
  /** 시세 줄 — 값 또는 까닭. */
  const quoteRows = $derived.by(() => {
    const none = q ? null : (live?.watch_blank_reason ?? '실시간 시세 대기 — 수집기가 이 종목을 받는 중이 아님');
    // 시세가 통째로 없으면 줄마다 같은 사유를 되풀이하지 않는다 — 줄은 "—", 사유는 머리 아래 한 줄(quoteNone, 2026-11-02 화면 점검).
    const row = (k: string, v: string | null, why: string, cls = '') => ({ k, v, why: v === null ? (none ? '—' : why) : null, cls });
    const today = lastBar && q?.quoted_at ? lastBar.date === q.quoted_at.slice(0, 10) : false;
    return [
      row('전일 종가', q?.prev_close ? priceText(q.prev_close) : null, '수집기 시세에 전일 종가 없음'),
      row('시가', q?.day_open ? priceText(q.day_open) : null, '오늘 시가 미수신', tone(q?.day_open ?? null)),
      row('고가', q?.day_high ? priceText(q.day_high) : null, '오늘 고가 미수신', tone(q?.day_high ?? null)),
      row('저가', q?.day_low ? priceText(q.day_low) : null, '오늘 저가 미수신', tone(q?.day_low ?? null)),
      row('거래량', q?.day_volume !== null && q?.day_volume !== undefined ? n.format(q.day_volume) : null, '오늘 거래량 미수신'),
      row('거래대금', today && lastBar?.turnover ? `${n.format(Math.round(Number(lastBar.turnover) / 1e8))}억` : null, '수집기 시세에 거래대금 칸 없음 — 오늘 일봉 적재 뒤 보임'),
      row('상한가 · 하한가', null, '제한폭 미제공'),
      row('회전율 · 전일 같은 시각 대비', null, '미제공'),
    ];
  });
  const cttr = $derived(flow?.strength.cttr_last ?? null);
  /** 프로그램 매매 — 마지막 회차의 매수 · 매도 · 순매수(수량, 주). 차익/비차익 · 비중은 원천 없음. */
  const prog = $derived(flow?.investor.program.at(-1) ?? null);

  const phone = $derived(viewport.narrow);
  let sheet = $state<'quote' | 'days' | 'prog' | null>(null);
  let sheetOpen = $state(false);
  function openSheet(k: 'quote' | 'days' | 'prog') {
    sheet = k;
    sheetOpen = true;
  }
  /** 시세가 통째로 없을 때의 사유(한 번만). */
  const quoteNone = $derived(q ? null : (live?.watch_blank_reason ?? '실시간 시세 대기 — 수집기가 이 종목을 받는 중이 아님'));
  const quoteFacts = $derived<Fact[]>(quoteRows.map((r) => ({ label: r.k, value: r.v, why: r.why, tone: r.cls === 'up' ? 'up' : r.cls === 'down' ? 'down' : null })));
  /** 시세 행 회색 줄 — 고가 · 저가(없으면 사유 한 번). */
  const quoteLine = $derived.by(() => {
    if (quoteNone) return quoteNone;
    const hi = quoteRows.find((r) => r.k === '고가')?.v ?? null;
    const lo = quoteRows.find((r) => r.k === '저가')?.v ?? null;
    return hi && lo ? `고 ${hi} · 저 ${lo}` : '오늘 고가 · 저가 미수신';
  });
  /** 투자자 일별 행 — 마지막 거래일의 세 주체 순매수(서버 값 그대로, 단위만 억). */
  const dayLine = $derived.by(() => {
    const rows = (daily?.rows ?? []).filter((r) => r.date).sort((a, b) => (a.date! < b.date! ? -1 : 1));
    const last = rows.at(-1);
    if (!last) return { line: dailyBlank ?? '종목 투자자 수급 없음', note: null };
    const unit = daily?.value_unit === 'KRW' ? 1e8 : 1;
    const sv = (v: number | null) => (v === null ? '—' : sn.format(Math.round(v / unit)));
    return {
      line: `외국인 ${sv(last.foreign_net_value)} · 기관 ${sv(last.institution_net_value)} · 개인 ${sv(last.individual_net_value)}${daily?.value_unit === 'KRW' ? '억' : ''}`,
      note: `${last.date!.slice(5).replace('-', '.')} · ${rows.length}거래일`,
    };
  });
  const progLine = $derived(
    prog
      ? flow?.investor.amount_unit === 'KRW' && prog.net_amount_krw !== null
        ? `순매수 금액 ${krw100m(prog.net_amount_krw)}`
        : '순매수 금액 단위 미확인'
      : flow
        ? (flow.investor.blank_reason ?? flow.investor.status_reason ?? (market === 'US' ? '미장 프로그램 매매 — 원천 없음' : '프로그램 매매 회차 없음'))
        : '장중 수급 받는 중',
  );
</script>

{#if phone}
<div class="bk">
  <section class="z ladder" aria-labelledby="bk-depth-p">
    <div class="zh"><h3 id="bk-depth-p">{market === 'KR' ? '10단 호가' : '호가'}</h3>{#if q?.book_received_at}<span class="m tnum">{q.source === 'KIS_WS' ? 'KIS 실시간' : 'KIS REST'} · {kstHm(q.book_received_at, now.ms)}</span>{/if}</div>
    <OrderBookPanel {live} {market} depth={10} />
    {#if totals}
      <p class="sum tnum">
        <span>매수 우위 <b class:up={totals.bid > totals.ask} class:down={totals.bid < totals.ask}>{sn.format(totals.bid - totals.ask)}</b></span>
        <span>매수/매도 잔량 <b>{totals.ask ? (totals.bid / totals.ask).toFixed(2) : '—'}배</b></span>
        {#if cttr}<span>체결강도 <b>{cttr}%</b></span>{/if}
      </p>
    {/if}
  </section>
  <div class="prows">
    <PhoneRow
      title="시세"
      line={quoteLine}
      value={q?.day_volume !== null && q?.day_volume !== undefined ? n.format(q.day_volume) : null}
      note={q?.day_volume !== null && q?.day_volume !== undefined ? '거래량' : null}
      label="시세 자세히"
      onopen={() => openSheet('quote')}
    />
  </div>
  <section class="z" aria-label="장중 수급 · 체결">
    <FlowIntradayPanel {market} env={flowEnv} error={flowError} pending={flowPending} onretry={onflowretry} />
    <p class="note">체결 목록 미제공 · 대량체결만</p>
  </section>
  <div class="prows">
    {#if market === 'KR'}
      <PhoneRow title="투자자 일별" line={dayLine.line} note={dayLine.note} label="투자자 일별 자세히" onopen={() => openSheet('days')} />
    {/if}
    <PhoneRow
      title="프로그램 매매"
      line={progLine}
      value={prog && prog.net_qty !== null ? sn.format(prog.net_qty) : null}
      valueTone={prog && prog.net_qty !== null ? (prog.net_qty > 0 ? 'up' : prog.net_qty < 0 ? 'down' : null) : null}
      note={prog ? `${prog.time} · 주` : null}
      label="프로그램 매매 자세히"
      onopen={() => openSheet('prog')}
    />
  </div>
</div>
{#if sheet}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label={sheet === 'quote' ? '시세' : sheet === 'days' ? '투자자 일별' : '프로그램 매매'} head={sheetHead}>
    <div class="sb">
      {#if sheet === 'quote'}
        {#if quoteNone}<p class="note">{quoteNone}</p>{:else}<FactList facts={quoteFacts} label="시세" />{/if}
        {#if q?.quoted_at}<p class="note">거래소 {kstHm(q.quoted_at, now.ms)}</p>{/if}
      {:else if sheet === 'days'}
        <FlowDays {daily} blank={dailyBlank} />
      {:else}
        {@render progBody()}
      {/if}
    </div>
  </Sheet>
{/if}
{:else}
<div class="bk">
  <div class="row">
    <section class="z ladder" aria-labelledby="bk-depth">
      <div class="zh"><h3 id="bk-depth">{market === 'KR' ? '10단 호가' : '호가'}</h3>{#if q?.book_received_at}<span class="m tnum">{q.source === 'KIS_WS' ? 'KIS 실시간' : 'KIS REST'} · {kstHm(q.book_received_at, now.ms)}</span>{/if}</div>
      <OrderBookPanel {live} {market} depth={10} />
      {#if totals}
        <p class="sum tnum">
          <span>매수 우위 <b class:up={totals.bid > totals.ask} class:down={totals.bid < totals.ask}>{sn.format(totals.bid - totals.ask)}</b></span>
          <span>매수/매도 잔량 <b>{totals.ask ? (totals.bid / totals.ask).toFixed(2) : '—'}배</b></span>
          {#if cttr}<span>체결강도 <b>{cttr}%</b></span>{/if}
        </p>
      {/if}
    </section>

    <section class="z quote" aria-labelledby="bk-quote">
      <div class="zh"><h3 id="bk-quote">시세</h3>{#if q?.quoted_at}<span class="m tnum">거래소 {kstHm(q.quoted_at, now.ms)}</span>{/if}</div>
      {#if quoteNone}
        {@const qn = headClause(quoteNone)}
        <p class="none" use:tip={qn.tip}>{qn.head}</p>
      {/if}
      {#each quoteRows as r (r.k)}
        <div class="kv">
          <span class="k">{r.k}</span>
          {#if r.v !== null}<span class="v tnum {r.cls}">{r.v}</span>{:else}<span class="why">{r.why}</span>{/if}
        </div>
      {/each}
    </section>
  </div>

  <div class="row">
    <section class="z wide" aria-label="장중 수급 · 체결">
      <FlowIntradayPanel {market} env={flowEnv} error={flowError} pending={flowPending} onretry={onflowretry} />
      <p class="note">체결 목록 미제공 · 대량체결만</p>
    </section>

    <div class="side">
      {#if market === 'KR'}
        <section class="z" aria-labelledby="bk-days">
          <div class="zh"><h3 id="bk-days">투자자 일별</h3><span class="m">외국인 · 기관 · 개인 순매수</span></div>
          <FlowDays {daily} blank={dailyBlank} />
        </section>
      {/if}
      <section class="z" aria-labelledby="bk-prog">
        <div class="zh"><h3 id="bk-prog">프로그램 매매</h3>{#if prog}<span class="m tnum">{prog.time} · 수량(주)</span>{/if}</div>
        {@render progBody()}
      </section>
    </div>
  </div>
</div>
{/if}

{#snippet sheetHead()}<h3 class="sh">{sheet === 'quote' ? '시세' : sheet === 'days' ? '투자자 일별 · 외국인 · 기관 · 개인 순매수' : `프로그램 매매${prog ? ` · ${prog.time} · 수량(주)` : ''}`}</h3>{/snippet}

{#snippet progBody()}
        {#if prog}
          <table class="tb">
            <thead><tr><th>구분</th><th class="r">매도</th><th class="r">매수</th><th class="r">순매수</th></tr></thead>
            <tbody>
              <tr>
                <td>합계</td>
                <td class="r tnum">{prog.sell_qty !== null ? n.format(prog.sell_qty) : '값 없음'}</td>
                <td class="r tnum">{prog.buy_qty !== null ? n.format(prog.buy_qty) : '값 없음'}</td>
                <td class="r tnum" class:up={(prog.net_qty ?? 0) > 0} class:down={(prog.net_qty ?? 0) < 0}>{prog.net_qty !== null ? sn.format(prog.net_qty) : '값 없음'}</td>
              </tr>
            </tbody>
          </table>
          <p class="note">
            {#if flow?.investor.amount_unit === 'KRW' && prog.net_amount_krw !== null}<span use:tip={flow.investor.amount_unit_basis}>순매수 금액 <b class="tnum" class:up={prog.net_amount_krw > 0} class:down={prog.net_amount_krw < 0}>{krw100m(prog.net_amount_krw)}</b>{#if prog.buy_amount_krw !== null && prog.sell_amount_krw !== null} (매수 {krw100m(prog.buy_amount_krw).replace(/^\+/, '')} · 매도 {krw100m(prog.sell_amount_krw).replace(/^\+/, '')}){/if} · {prog.time} 기준</span> · {:else if prog.net_amount_raw}순매수 금액 {prog.net_amount_raw}(단위 미확인 — 서버 갱신 전) · {/if}차익 · 비차익 구분 · 거래대금 비중 미제공
          </p>
        {:else if flow}
          <p class="note">{flow.investor.blank_reason ?? flow.investor.status_reason ?? (market === 'US' ? '미장 프로그램 매매 — 원천 없음' : '프로그램 매매 회차 없음')}</p>
        {:else}
          <p class="note">장중 수급 받는 중</p>
        {/if}
{/snippet}

<style>
  .bk {
    display: grid;
    gap: var(--sp-8);
    min-width: 0;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 40px;
    align-items: flex-start;
  }

  .z {
    min-width: 0;
    padding: 12px 0 16px;
    border-top: 1px solid var(--line);
  }

  .ladder {
    flex: 5 1 440px;
  }

  .quote {
    flex: 3 1 300px;
  }

  .wide {
    flex: 7 1 560px;
  }

  .side {
    flex: 4 1 340px;
    min-width: 0;
    display: grid;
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

  .sum {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 20px;
    margin-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sum b {
    font-weight: 500;
    color: var(--ink);
  }

  .kv {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0 16px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
    align-items: baseline;
  }

  .kv .k {
    color: var(--ink3);
  }

  .v {
    text-align: right;
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: right;
  }

  .none {
    margin: 0 0 4px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .tb {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tb th {
    font-weight: 500;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: left;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  .tb td {
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }

  .r {
    text-align: right;
  }

  .note {
    margin-top: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  /* 폰: 10단 호가가 본 화면, 나머지는 한 행씩(PhoneRow) · 시트. 글자 13px 이상. */
  .prows {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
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

  @media (max-width: 760px) {
    .z {
      padding: 8px 0 12px;
    }

    h3 {
      font-size: 16px;
    }

    .m,
    .note,
    .why {
      font-size: 13px;
    }

    .tb {
      font-size: 15px;
    }

    .tb th {
      font-size: 13px;
    }

    .tb td {
      padding: 8px 0;
    }

    .sum {
      gap: 4px 16px;
      font-size: 14px;
    }
  }
</style>
