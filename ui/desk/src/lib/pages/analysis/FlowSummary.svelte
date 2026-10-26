<script lang="ts">
  /**
   * 수급·시장 절 — 요약 한 묶음 + 추이 차트(2026-09-29 대표님 "생산자 표 나열 말고 요약·차트로").
   * 요약 줄은 각 원천의 마지막 행 값 그대로(합계·비율을 새로 만들지 않는다), 차트는 원천 일별 행을 그대로 선으로.
   * 투자자별 순매수 추이 선 차트는 지웠다(2026-10-14 개편 — 같은 원천을 수급 N거래일 막대 `FlowDays` 가 그린다, 정본 한 곳).
   * 금액 단위가 백만원(KIS)이면 억·조원으로 자리만 옮겨 적는다. 원천 표 전문은 아래 [원천 값 표]에 접어 둔다.
   * 펀드 · ETF 보유(N-PORT, plan/UI.md §26.2) = 13F 줄 바로 아래 한 줄(발행주식 대비 · 보유 펀드 수 · 보고 기준) — 누르면 주주 절의 표.
   * 폰(≤ 760px, 2026-10-26 — 한 줄에 다섯 값이 두 줄로 접히던 것): 요약 줄마다 한 행(`PhoneRow` — 항목 · 날짜 | 머리 값 하나, 회색 줄 =
   * 나머지 값). 머리 값은 데스크 줄의 첫 값(외국인 · 거래 비중 · 잔고 · 잔고율 · 기관 수)이고 나머지 값도 다 싣는다.
   */
  import type { Block, FlowBody } from '../../data/instrument';
  import type { StockHoldersEnvelope } from '../../data/nport';
  import type { FetchError } from '../../data/protocol';
  import { describeError } from '../../data/protocol';
  import { measuredWhy, NPORT_KR_GAP, ratioPctText } from './nportView';
  import type { LineSeries } from '../../components/lineChart';
  import LineChart from '../../components/LineChart.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { field, numberText } from './view';

  let {
    body,
    market,
    funds = null,
    onfunds,
  }: {
    body: FlowBody;
    market: 'KR' | 'US';
    funds?: { env: StockHoldersEnvelope | null; error: FetchError | null; pending: boolean } | null;
    onfunds?: () => void;
  } = $props();
  const fd = $derived(funds?.env?.data ?? null);

  type Row = Record<string, unknown>;
  const rowsOf = (v: unknown, key: string): Row[] => {
    const list = field(v, key);
    return Array.isArray(list) ? list.filter((r): r is Row => typeof r === 'object' && r !== null) : [];
  };
  const num = (r: Row | null, k: string): number | null => {
    const v = r ? r[k] : null;
    return typeof v === 'number' && Number.isFinite(v) ? v : null;
  };
  const str = (r: Row | null, k: string): string | null => {
    const v = r ? r[k] : null;
    return typeof v === 'string' ? v : null;
  };
  const valueOf = (b: Block | null | undefined): Row | null => (b && b.value && typeof b.value === 'object' && !Array.isArray(b.value) ? (b.value as Row) : null);

  /** 백만원 → 억·조원(자리만 옮김). */
  function krwM(v: number | null): string {
    if (v === null) return '—';
    const sign = v > 0 ? '+' : v < 0 ? '−' : '';
    const a = Math.abs(v);
    if (a >= 1_000_000) return `${sign}${(a / 1_000_000).toFixed(2)}조원`;
    return `${sign}${Math.round(a / 100).toLocaleString('ko-KR')}억원`;
  }
  const signedQty = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}주`);
  const pct = (v: number | null, digits = 2) => (v === null ? '—' : `${v.toFixed(digits)}%`);
  const signedPct = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`);
  const md = (d: string) => (d.length >= 10 ? `${d.slice(5, 7)}.${d.slice(8, 10)}` : d);

  // ── 국장: 투자자별(일별 정산 원천 우선 · 없으면 종목분석 원천) ──
  const investorRows = $derived.by((): Row[] => {
    const daily = body.investor_daily?.rows ?? [];
    if (daily.length) return daily as unknown as Row[];
    return rowsOf(body.investor_flow.value, 'rows');
  });
  /** 금액 → 백만원 배수: KIS 원문(백만원) = 1 · 정본 investor_flows(원, DAT-29) = 10⁻⁶ · 그 밖 = 금액 표기 안 함(수량으로). */
  const investorScale = $derived.by((): number | null => {
    const u = body.investor_daily?.rows.length ? body.investor_daily.value_unit : field(body.investor_flow.value, 'value_unit');
    return u === 'KIS_TR_PBMN' ? 1 : u === 'KRW' ? 1e-6 : null;
  });
  const investorMillion = $derived(investorScale !== null);
  /** 금액 칸 → 백만원(자리만 옮김). */
  const million = (v: number | null): number | null => (v === null || investorScale === null ? null : v * investorScale);
  const lastInv = $derived(investorRows.at(-1) ?? null);
  const sale = $derived(rowsOf(body.short_flow.value, 'sale_rows'));
  const loan = $derived(rowsOf(body.short_flow.value, 'loan_rows'));
  const credit = $derived(rowsOf(body.credit_balance.value, 'rows'));
  const lastSale = $derived(sale.at(-1) ?? null);
  const lastLoan = $derived(loan.at(-1) ?? null);
  const lastCredit = $derived(credit.at(-1) ?? null);
  const si = $derived(valueOf(body.short_interest));
  const io = $derived(market === 'US' ? valueOf(body.institutional_ownership) : null);

  const line = (rows: Row[], k: string, scale = 1) =>
    rows.map((r) => ({ x: str(r, 'date') ?? '', y: ((y) => (y === null ? null : y * scale))(num(r, k)) })).filter((p) => p.x);
  const saleSeries = $derived<LineSeries[]>(sale.length > 1 ? [{ id: 's', label: '공매도 거래 비중', points: line(sale, 'short_volume_ratio_pct'), tone: 'warn' }] : []);
  const loanSeries = $derived<LineSeries[]>(loan.length > 1 ? [{ id: 'l', label: '대차 잔고', points: line(loan, 'balance_qty'), tone: 'ink' }] : []);
  const creditSeries = $derived<LineSeries[]>(credit.length > 1 ? [{ id: 'c', label: '신용 잔고율', points: line(credit, 'loan_balance_ratio_pct'), tone: 'ink' }] : []);

  const topRows = (k: string, n = 5) => (io ? rowsOf(io, k).slice(0, n) : []);

  const phone = $derived(viewport.narrow);
  const toneOf = (v: number | null): 'up' | 'down' | null => (v === null ? null : v > 0 ? 'up' : v < 0 ? 'down' : null);
  const joinL = (...xs: (string | null | false)[]) => xs.filter((x): x is string => !!x).join(' · ') || null;
  /** 투자자 한 주체의 순매수 글자(데스크 줄과 같은 규칙 — 금액 단위가 확인되면 억·조원, 아니면 주). */
  const who = (k: 'foreign' | 'institution' | 'individual' | 'pension') =>
    investorMillion ? krwM(million(num(lastInv, `${k}_net_value`))) : signedQty(num(lastInv, `${k}_net_qty`));
</script>

<div class="fs">
  {#if phone}
  <div class="plist">
    {#if market === 'KR' && lastInv}
      <PhoneRow
        title="투자자 순매수"
        aside={md(str(lastInv, 'date') ?? '')}
        line={joinL(`기관 ${who('institution')}`, `개인 ${who('individual')}`, num(lastInv, 'pension_net_qty') !== null && `연기금 ${who('pension')}`)}
        value={who('foreign')}
        valueTone={toneOf(num(lastInv, 'foreign_net_qty'))}
        note="외국인"
      />
    {/if}
    {#if lastSale}
      <PhoneRow
        title="공매도 거래"
        aside={md(str(lastSale, 'date') ?? '')}
        line={joinL(num(lastSale, 'short_qty') !== null && `${numberText(num(lastSale, 'short_qty'))}주`, market === 'US' && 'FINRA 공개 거래분')}
        value={pct(num(lastSale, 'short_volume_ratio_pct'))}
        note="거래 비중"
      />
    {/if}
    {#if si}
      <PhoneRow
        title="공매도 잔고"
        aside={str(si, 'data_date') ? md(str(si, 'data_date') as string) : null}
        line={joinL(num(si, 'short_ratio_pct') !== null && `주식 수 대비 ${pct(num(si, 'short_ratio_pct'))}`, num(si, 'rel_change_pct') !== null && `직전 대비 ${signedPct(num(si, 'rel_change_pct'))}`, body.short_interest.health === 'STALE' && '지연')}
        value={`${numberText(num(si, 'balance_qty'))}주`}
      />
    {/if}
    {#if lastLoan}
      <PhoneRow
        title="대차 잔고"
        aside={md(str(lastLoan, 'date') ?? '')}
        line={num(lastLoan, 'balance_change_qty') !== null ? `전일 대비 ${signedQty(num(lastLoan, 'balance_change_qty'))}` : null}
        value={`${numberText(num(lastLoan, 'balance_qty'))}주`}
      />
    {/if}
    {#if lastCredit}
      <PhoneRow
        title="신용 잔고"
        aside={md(str(lastCredit, 'date') ?? '')}
        line={num(lastCredit, 'loan_balance_qty') !== null ? `${numberText(num(lastCredit, 'loan_balance_qty'))}주` : null}
        value={pct(num(lastCredit, 'loan_balance_ratio_pct'))}
        note="잔고율"
      />
    {/if}
    {#if io}
      <PhoneRow
        title="기관 보유(13F)"
        aside={`${str(io, 'report_period') ?? ''} 분기`}
        line={joinL(`${numberText(num(io, 'reported_shares'))}주`, num(io, 'comparable_shares_change_pct') !== null && `직전 분기 대비 ${signedPct(num(io, 'comparable_shares_change_pct'))}`, '분기 보유량 — 매매 흐름 아님')}
        value={`${numberText(num(io, 'manager_count'))}곳`}
      />
    {/if}
    {#if funds && market === 'US'}
      {#if fd}
        {@const why = measuredWhy(fd.summary.pct_of_outstanding)}
        <PhoneRow
          title="펀드 · ETF 보유(N-PORT)"
          aside={fd.summary.report_dates ? `${fd.summary.report_dates.to} 보고까지` : null}
          line={joinL(`${fd.summary.holders.toLocaleString('ko-KR')}곳`, why?.text ?? null, '13F 와 더하지 않음')}
          value={ratioPctText(fd.summary.pct_of_outstanding)}
          note="발행주식 대비"
          onopen={onfunds}
        />
      {:else}
        <PhoneRow title="펀드 · ETF 보유(N-PORT)" line={funds.error ? `펀드 보유를 읽지 못함 — ${describeError(funds.error)}` : '받는 중'} />
      {/if}
    {:else if market === 'KR'}
      <div use:tip={NPORT_KR_GAP}><PhoneRow title="펀드 · ETF 보유" line={NPORT_KR_GAP} /></div>
    {/if}
  </div>
  {:else}
  <dl class="sum">
    {#if market === 'KR' && lastInv}
      <div class="row">
        <dt>투자자 순매수 <span class="d">{md(str(lastInv, 'date') ?? '')}</span></dt>
        <dd>
          <span>외국인 <b class:up={(num(lastInv, 'foreign_net_qty') ?? 0) > 0} class:down={(num(lastInv, 'foreign_net_qty') ?? 0) < 0}>{investorMillion ? krwM(million(num(lastInv, 'foreign_net_value'))) : signedQty(num(lastInv, 'foreign_net_qty'))}</b></span>
          <span>기관 <b class:up={(num(lastInv, 'institution_net_qty') ?? 0) > 0} class:down={(num(lastInv, 'institution_net_qty') ?? 0) < 0}>{investorMillion ? krwM(million(num(lastInv, 'institution_net_value'))) : signedQty(num(lastInv, 'institution_net_qty'))}</b></span>
          <span>개인 <b class:up={(num(lastInv, 'individual_net_qty') ?? 0) > 0} class:down={(num(lastInv, 'individual_net_qty') ?? 0) < 0}>{investorMillion ? krwM(million(num(lastInv, 'individual_net_value'))) : signedQty(num(lastInv, 'individual_net_qty'))}</b></span>
          {#if num(lastInv, 'pension_net_qty') !== null}<span class="dim">연기금 {investorMillion ? krwM(million(num(lastInv, 'pension_net_value'))) : signedQty(num(lastInv, 'pension_net_qty'))}</span>{/if}
        </dd>
      </div>
    {/if}
    {#if lastSale}
      <div class="row">
        <dt>공매도 거래 <span class="d">{md(str(lastSale, 'date') ?? '')}</span></dt>
        <dd>
          <span>거래 비중 <b>{pct(num(lastSale, 'short_volume_ratio_pct'))}</b></span>
          {#if num(lastSale, 'short_qty') !== null}<span class="dim">{numberText(num(lastSale, 'short_qty'))}주</span>{/if}
          {#if market === 'US'}<span class="dim" use:tip={body.short_flow.note}>FINRA 공개 거래분</span>{/if}
        </dd>
      </div>
    {/if}
    {#if si}
      <div class="row">
        <dt>공매도 잔고 <span class="d">{str(si, 'data_date') ? md(str(si, 'data_date') as string) : ''}</span></dt>
        <dd>
          <span><b>{numberText(num(si, 'balance_qty'))}주</b></span>
          {#if num(si, 'short_ratio_pct') !== null}<span>주식 수 대비 <b>{pct(num(si, 'short_ratio_pct'))}</b></span>{/if}
          {#if num(si, 'rel_change_pct') !== null}<span class="dim">직전 대비 {signedPct(num(si, 'rel_change_pct'))}</span>{/if}
          {#if body.short_interest.health === 'STALE'}<span class="dim warn" use:tip={body.short_interest.note}>지연</span>{/if}
        </dd>
      </div>
    {/if}
    {#if lastLoan}
      <div class="row">
        <dt>대차 잔고 <span class="d">{md(str(lastLoan, 'date') ?? '')}</span></dt>
        <dd>
          <span><b>{numberText(num(lastLoan, 'balance_qty'))}주</b></span>
          {#if num(lastLoan, 'balance_change_qty') !== null}<span class="dim">전일 대비 {signedQty(num(lastLoan, 'balance_change_qty'))}</span>{/if}
        </dd>
      </div>
    {/if}
    {#if lastCredit}
      <div class="row">
        <dt>신용 잔고 <span class="d">{md(str(lastCredit, 'date') ?? '')}</span></dt>
        <dd>
          <span>잔고율 <b>{pct(num(lastCredit, 'loan_balance_ratio_pct'))}</b></span>
          {#if num(lastCredit, 'loan_balance_qty') !== null}<span class="dim">{numberText(num(lastCredit, 'loan_balance_qty'))}주</span>{/if}
        </dd>
      </div>
    {/if}
    {#if io}
      <div class="row">
        <dt>기관 보유(13F) <span class="d">{str(io, 'report_period') ?? ''} 분기</span></dt>
        <dd>
          <span><b>{numberText(num(io, 'manager_count'))}곳</b> · {numberText(num(io, 'reported_shares'))}주</span>
          {#if num(io, 'comparable_shares_change_pct') !== null}
            <span use:tip={'직전 분기와 이번 분기를 모두 보고한 기관만 비교(서버 값)'}>직전 분기 대비 <b class:up={(num(io, 'comparable_shares_change_pct') ?? 0) > 0} class:down={(num(io, 'comparable_shares_change_pct') ?? 0) < 0}>{signedPct(num(io, 'comparable_shares_change_pct'))}</b></span>
          {/if}
          <span class="dim" use:tip={body.institutional_ownership.note}>분기 보유량 — 매매 흐름 아님</span>
        </dd>
      </div>
    {/if}
    {#if funds && market === 'US'}
      <div class="row">
        <dt>펀드 · ETF 보유(N-PORT){#if fd?.summary.report_dates}<span class="d">{fd.summary.report_dates.to} 보고까지</span>{/if}</dt>
        <dd>
          {#if fd}
            {@const why = measuredWhy(fd.summary.pct_of_outstanding)}
            <button type="button" class="jump" onclick={() => onfunds?.()} use:tip={fd.lag}>
              발행주식 대비 <b>{ratioPctText(fd.summary.pct_of_outstanding)}</b> · {fd.summary.holders.toLocaleString('ko-KR')}곳
            </button>
            {#if why}<span class="dim" use:tip={why.tip}>{why.text}</span>{/if}
            <span class="dim">분기 보유량 — 13F 와 더하지 않음</span>
          {:else if funds.error}
            <span class="dim" use:tip={describeError(funds.error)}>펀드 보유를 읽지 못함</span>
          {:else}
            <span class="dim">받는 중</span>
          {/if}
        </dd>
      </div>
    {:else if market === 'KR'}
      <div class="row">
        <dt>펀드 · ETF 보유</dt>
        <dd><span class="dim">{NPORT_KR_GAP}</span></dd>
      </div>
    {/if}
  </dl>
  {/if}

  {#if saleSeries.length || loanSeries.length || creditSeries.length}
    <div class="minis">
      {#if saleSeries.length}
        <figure>
          <figcaption>공매도 거래 비중 <span class="dim">— {sale.length}거래일</span></figcaption>
          <LineChart series={saleSeries} height={140} yFormat={(v) => pct(v)} xFormat={md} label="공매도 거래 비중 일별" />
        </figure>
      {/if}
      {#if loanSeries.length}
        <figure>
          <figcaption>대차 잔고 <span class="dim">— {loan.length}거래일</span></figcaption>
          <LineChart series={loanSeries} height={140} yFormat={(v) => `${numberText(v)}주`} yTickFormat={(v) => `${Math.round(v / 10_000).toLocaleString('ko-KR')}만`} xFormat={md} label="대차 잔고 일별" />
        </figure>
      {/if}
      {#if creditSeries.length}
        <figure>
          <figcaption>신용 잔고율 <span class="dim">— {credit.length}거래일</span></figcaption>
          <LineChart series={creditSeries} height={140} yFormat={(v) => pct(v)} xFormat={md} label="신용 잔고율 일별" />
        </figure>
      {/if}
    </div>
  {/if}

  {#if io}
    <div class="io">
      {#each [{ k: 'top_managers', t: '보유 상위 기관', v: 'reported_shares' }, { k: 'top_increases', t: '많이 늘린 기관', v: 'shares_change' }, { k: 'top_decreases', t: '많이 줄인 기관', v: 'shares_change' }] as g (g.k)}
        {@const rows = topRows(g.k)}
        {#if rows.length}
          <div>
            <h3>{g.t}</h3>
            <ol>
              {#each rows as r, i (i)}
                <li>
                  <span class="who">{str(r, 'manager_name') ?? '—'}</span>
                  <span class="tnum" class:up={g.v === 'shares_change' && (num(r, g.v) ?? 0) > 0} class:down={g.v === 'shares_change' && (num(r, g.v) ?? 0) < 0}>{g.v === 'shares_change' ? signedQty(num(r, g.v)) : `${numberText(num(r, g.v))}주`}</span>
                </li>
              {/each}
            </ol>
          </div>
        {/if}
      {/each}
    </div>
  {/if}
</div>

<style>
  .fs {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .sum {
    display: grid;
    min-width: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 148px minmax(0, 1fr);
    column-gap: 12px;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .d {
    margin-left: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  b {
    font-weight: 600;
    color: var(--ink);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .warn {
    color: var(--ink);
  }

  .jump {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    color: var(--ink2);
    cursor: pointer;
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  figure {
    display: grid;
    gap: 6px;
    min-width: 0;
    margin: 0;
  }

  figcaption {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .minis {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--sp-16) var(--gutter);
    min-width: 0;
  }

  .io {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: var(--sp-16) var(--gutter);
    min-width: 0;
  }

  h3 {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
    margin-bottom: 4px;
  }

  ol {
    display: grid;
  }

  li {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .who {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  @media (max-width: 640px) {
    .row {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 2px;
    }
  }

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    figcaption,
    h3 {
      font-size: 15px;
    }

    .dim {
      font-size: 13px;
    }

    li {
      min-height: 44px;
      align-items: center;
      font-size: 15px;
    }
  }
</style>
