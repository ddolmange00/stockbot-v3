<script lang="ts">
  /**
   * 판매수익(정민님 2026-10-29 토스 판매수익 화면 그대로 — "그날 판 거에 대해서 … 여러 건이면 그 한날에 분할매도해서 수익을 봐도 합해서"):
   * 달 고르기 · 그달 판매수익 큰 숫자(수익률) · [일별 | 종목별 합계]. 일별 = 날짜마다 시장 합계 한 줄 + 종목 한 줄씩(그날 나눠 판 것은
   * 서버가 이미 합친 값), 종목별 합계 = 그달 종목마다 한 줄. 값은 모두 서버 `realized.sales_days` · `sales_months` — 화면은 더하지 않는다.
   * 판매수익 = 매도 금액 − 평단 원가 − 수수료 · 세금, 수익률 = ÷ 판 주식의 원가.
   */
  import type { PnlSaleRow, PnlSales } from '../../data/runtimePnl';
  import { decimalDirection } from './view';

  let {
    sales,
    why,
    market,
    money,
    pctText,
  }: {
    sales: PnlSales | null;
    why: string | null;
    market: 'KR' | 'US';
    money: (v: string | null, signed?: boolean) => string;
    pctText: (v: string | null) => string | null;
  } = $props();

  const months = $derived(sales?.months ?? []);
  let monthIdx = $state(0);
  const month = $derived(months[Math.min(monthIdx, Math.max(months.length - 1, 0))] ?? null);
  const days = $derived(month && sales ? sales.days.filter((x) => x.session.startsWith(month.month)) : []);
  type View = 'day' | 'stock';
  let view = $state<View>('day');

  const MARKET = $derived(market === 'KR' ? '국내주식' : '해외주식');
  const WEEKDAY = ['일', '월', '화', '수', '목', '금', '토'];
  const dayTitle = (session: string) => {
    const [y, m, dd] = session.split('-').map(Number);
    return `${m}월 ${dd}일 (${WEEKDAY[new Date(Date.UTC(y, m - 1, dd)).getUTCDay()]})`;
  };
  const monthTitle = (ym: string) => `${Number(ym.slice(5, 7))}월`;
  const dir = (v: string | null) => decimalDirection(v);
  /** 금액 · 수익률 한 묶음 글자 — `+8,106원(2.7%)`. */
  const amountPct = (v: string | null, pct: string | null) => `${money(v, true)}${pct !== null ? `(${(pctText(pct) ?? '').replace(/^\+/, '')})` : ''}`;
  const label = (r: PnlSaleRow) => r.name ?? r.symbol ?? r.instrument_id;
</script>

<section class="sales" aria-label="판매수익">
  {#if sales === null}
    <p class="why">판매수익 — {why ?? '서버가 판매수익을 싣지 않음'}</p>
  {:else if month === null}
    <p class="empty">아직 판 종목 없음</p>
  {:else}
    <div class="mn">
      <button type="button" class="nv press" aria-label="이전 달" disabled={monthIdx >= months.length - 1} onclick={() => monthIdx++}>◀</button>
      <span class="mt tnum">{monthTitle(month.month)}</span>
      <button type="button" class="nv press" aria-label="다음 달" disabled={monthIdx === 0} onclick={() => monthIdx--}>▶</button>
    </div>
    <p class="total tnum dir-{dir(month.realized)}">{amountPct(month.realized, month.pct)}</p>

    <div class="seg" role="group" aria-label="보기">
      <button type="button" class="sb press" aria-pressed={view === 'day'} onclick={() => (view = 'day')}>일별</button>
      <button type="button" class="sb press" aria-pressed={view === 'stock'} onclick={() => (view = 'stock')}>종목별 합계</button>
    </div>

    {#if view === 'day'}
      {#each days as x (x.session)}
        <div class="day">
          <h4 class="dt">{dayTitle(x.session)}</h4>
          <p class="mk tnum">{MARKET} <span class="dir-{dir(x.realized)}">{money(x.realized, true)}{x.pct !== null ? ` (${(pctText(x.pct) ?? '').replace(/^\+/, '')})` : ''}</span></p>
          <ul>
            {#each x.instruments as r (r.instrument_id)}
              <li class="row">
                <span class="av" aria-hidden="true">{label(r).slice(0, 1)}</span>
                <span class="nm">{label(r)}</span>
                <span class="fig tnum">
                  <span class="amt dir-{dir(r.realized)}">{money(r.realized, true)}</span>
                  {#if r.pct !== null}<span class="pc dir-{dir(r.pct)}">{(pctText(r.pct) ?? '').replace(/^\+/, '')}</span>{/if}
                </span>
              </li>
            {/each}
          </ul>
        </div>
      {/each}
    {:else}
      <ul class="stocks">
        {#each month.instruments as r (r.instrument_id)}
          <li class="row">
            <span class="av" aria-hidden="true">{label(r).slice(0, 1)}</span>
            <span class="nm">{label(r)}</span>
            <span class="fig tnum">
              <span class="amt dir-{dir(r.realized)}">{money(r.realized, true)}</span>
              {#if r.pct !== null}<span class="pc dir-{dir(r.pct)}">{(pctText(r.pct) ?? '').replace(/^\+/, '')}</span>{/if}
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  .sales {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .mn {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--sp-16);
  }

  .mt {
    font-size: var(--fs-18, 18px);
    font-weight: 600;
    color: var(--ink);
  }

  .nv {
    min-width: 44px;
    min-height: 44px;
    border: 0;
    background: transparent;
    color: var(--ink2);
    font: inherit;
    font-size: var(--fs-14, 14px);
    cursor: pointer;
  }

  .nv:disabled {
    color: var(--ink3);
    opacity: 0.4;
    cursor: default;
  }

  .total {
    margin: 0;
    font-size: 30px;
    font-weight: 700;
    line-height: 1.2;
    color: var(--ink);
  }

  .seg {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
    padding: 4px;
    border-radius: 12px;
    background: var(--s2);
  }

  .sb {
    min-height: 40px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
    font: inherit;
    font-size: var(--fs-15, 15px);
    cursor: pointer;
  }

  .sb[aria-pressed='true'] {
    background: var(--s3);
    color: var(--ink);
    font-weight: 600;
  }

  .day {
    display: grid;
    gap: var(--sp-8);
    padding-top: var(--sp-8);
  }

  .dt {
    margin: 0;
    font-size: var(--fs-16, 16px);
    font-weight: 600;
    color: var(--ink);
  }

  .mk {
    margin: 0;
    font-size: var(--fs-14, 14px);
    color: var(--ink2);
  }

  ul {
    display: grid;
    gap: var(--sp-8);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .row {
    display: grid;
    grid-template-columns: 44px minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--sp-16);
    min-height: 56px;
  }

  .av {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 50%;
    background: var(--s2);
    color: var(--ink2);
    font-size: var(--fs-15, 15px);
    font-weight: 600;
  }

  .nm {
    overflow: hidden;
    color: var(--ink);
    font-size: var(--fs-16, 16px);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fig {
    display: grid;
    justify-items: end;
    gap: 2px;
  }

  .amt {
    font-size: var(--fs-16, 16px);
    font-weight: 600;
  }

  .pc {
    font-size: var(--fs-14, 14px);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .why,
  .empty {
    margin: 0;
    color: var(--ink3);
    font-size: var(--fs-14, 14px);
  }
</style>
