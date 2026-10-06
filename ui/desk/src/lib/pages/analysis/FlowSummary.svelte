<script lang="ts">
  /**
   * 수급·가격 탭 맨 위 — 요약 한 묶음 + 추이 차트(2026-09-29 대표님 "생산자 표 나열 말고 요약·차트로").
   * 요약 줄은 각 원천의 마지막 행 값 그대로(합계·비율을 새로 만들지 않는다), 차트는 원천 일별 행을 그대로 선으로.
   * 금액 단위가 백만원(KIS)이면 억·조원으로 자리만 옮겨 적는다. 원천 표 전문은 아래 [원천 값 표]에 접어 둔다.
   */
  import type { Block, FlowBody } from '../../data/instrument';
  import type { LineSeries } from '../../components/lineChart';
  import LineChart from '../../components/LineChart.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { field, numberText } from './view';

  let { body, market }: { body: FlowBody; market: 'KR' | 'US' } = $props();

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
  /** 축 눈금(백만원) — 부호 없이 짧게: 1.2조 · 3,800억. */
  function krwTick(v: number): string {
    const a = Math.abs(v);
    const s = v < 0 ? '−' : '';
    if (a >= 1_000_000) return `${s}${(a / 1_000_000).toFixed(a >= 10_000_000 ? 0 : 1)}조`;
    return `${s}${Math.round(a / 100).toLocaleString('ko-KR')}억`;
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
  const invSeries = $derived.by((): LineSeries[] => {
    if (!investorRows.length) return [];
    const k = investorMillion ? 'value' : 'qty';
    const scale = investorScale ?? 1;
    return [
      { id: 'f', label: '외국인', points: line(investorRows, `foreign_net_${k}`, scale), tone: 'accent' },
      { id: 'i', label: '기관', points: line(investorRows, `institution_net_${k}`, scale), tone: 'ink' },
      { id: 'p', label: '개인', points: line(investorRows, `individual_net_${k}`, scale), tone: 'muted' },
    ];
  });
  const saleSeries = $derived<LineSeries[]>(sale.length > 1 ? [{ id: 's', label: '공매도 거래 비중', points: line(sale, 'short_volume_ratio_pct'), tone: 'warn' }] : []);
  const loanSeries = $derived<LineSeries[]>(loan.length > 1 ? [{ id: 'l', label: '대차 잔고', points: line(loan, 'balance_qty'), tone: 'ink' }] : []);
  const creditSeries = $derived<LineSeries[]>(credit.length > 1 ? [{ id: 'c', label: '신용 잔고율', points: line(credit, 'loan_balance_ratio_pct'), tone: 'ink' }] : []);

  const topRows = (k: string, n = 5) => (io ? rowsOf(io, k).slice(0, n) : []);
</script>

<div class="fs">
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
  </dl>

  {#if invSeries.length}
    <figure>
      <figcaption>
        투자자별 순매수 추이 <span class="dim">— {investorRows.length}거래일 · {investorMillion ? '금액' : '수량(주)'}</span>
        {#each invSeries as s (s.id)}<span class="lg"><i class="sw {s.tone}"></i>{s.label}</span>{/each}
      </figcaption>
      <LineChart
        series={invSeries}
        height={200}
        baseline={0}
        yFormat={(v) => (investorMillion ? krwM(v) : signedQty(v))}
        yTickFormat={(v) => (investorMillion ? krwTick(v) : numberText(v))}
        xFormat={md}
        deltaLabel="전일 대비"
        label="투자자별 순매수 일별 — 외국인 · 기관 · 개인"
      />
    </figure>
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
    color: var(--warn);
  }

  figure {
    display: grid;
    gap: 6px;
    min-width: 0;
    margin: 0;
  }

  .lg {
    margin-left: 12px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink2);
  }

  .sw {
    display: inline-block;
    width: 12px;
    height: 2px;
    margin-right: 4px;
    vertical-align: middle;
    background: var(--ink);
  }

  .sw.accent {
    background: var(--accent);
  }

  .sw.muted {
    background: var(--ink3);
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
</style>
