<script lang="ts">
  /**
   * 실거래 계좌 하나의 장부(STAGE-BOUNDARIES §9-6 ②③⑤) — 켜기 패널의 계좌 줄 아래. `ui.runtime_live_book.v1` 그대로.
   * - 맨 위 한 줄: 보유 종목 · 진행 중 주문 · 실현 · 평가 손익(러너 장부) · 두 쪽이 다른 곳의 수(서버 판정을 세기만).
   * - 펼치면 보유(러너 장부의 로트 · 토스의 보유 · 맞춤 · 예비 손절과 그 기록), 주문(집행 대 토스), 체결, 토스에만 있는 주문, 손익과 그 기준.
   * - 두 쪽이 다르면 둘 다 보인다 — 화면은 한쪽을 고르지 않고 손익을 계산하지 않는다. 로트의 장부(자동 · 사람)와 사람이 손댄 자동 로트는
   *   러너가 적은 그대로.
   */
  import { requestJson, type RequestError } from '../../data/http';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { reasonText } from '../../blank';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import LotOrigin from '../../shell/LotOrigin.svelte';
  import { backupOutcomeLine } from './live';
  import { purposeOf } from './orderBook';
  import { say } from '../../glossary';
  import { HOLDING_DIFFERS, ORDER_DIFFERS, bookCounts, liveBookPath, parseLiveBookModel, type LiveBookEnvelope } from './liveBook';
  import { decimalText, moneyText } from './view';

  let { accountId, currency }: { accountId: string; currency: string } = $props();

  /**
   * 펼쳐 볼 때만 30초(집행이 상태를 다시 쓰는 박자), 접혀 있으면 2분 — 요약 줄이 조용히 낡지 않을 만큼만. 이 모델은 요청마다 러너 · 실거래
   * 집행 · 토스 저장소를 읽으므로 켜기 패널의 30초 박자(파일 하나)와 같게 두지 않는다.
   */
  const POLL_OPEN_MS = 30_000;
  const POLL_CLOSED_MS = 120_000;

  let model = $state.raw<LiveBookEnvelope | null>(null);
  let error = $state.raw<RequestError | null>(null);
  let open = $state(false);

  /** 앞 요청이 끝나기 전에는 다시 묻지 않는다(서버 작업이 쌓이지 않게) · 숨은 탭은 묻지 않는다(첫 읽기 제외). */
  // 반응 상태가 아닌 일반 변수 — $effect 안의 load 가 읽어도 효과를 다시 돌리지 않는다.
  let loading = false;
  let loaded = false;

  function load(): void {
    if (loading || (loaded && document.visibilityState === 'hidden')) return;
    loading = true;
    void requestJson(liveBookPath(accountId), { method: 'GET' }, parseLiveBookModel).then((got) => {
      loading = false;
      if (got.ok) {
        loaded = true;
        model = got.value;
        error = null;
      } else error = got.error;
    });
  }

  // 펼치면 바로 다시 읽고 박자를 바꾼다.
  $effect(() => {
    const every = open ? POLL_OPEN_MS : POLL_CLOSED_MS;
    load();
    const timer = setInterval(load, every);
    return () => clearInterval(timer);
  });

  const d = $derived(model?.data ?? null);
  const counts = $derived(d ? bookCounts(d) : null);

  function stamp(iso: string | null): string {
    return iso ? kstStamp(iso, now.minute) : '—';
  }

  function money(value: string | null | undefined): string | null {
    return value ? moneyText(value, currency) : null;
  }
</script>

<div class="lb">
  {#if error && !d}
    <p class="warn">실거래 장부를 읽지 못함 — {error.message}</p>
  {:else if d && counts}
    {@const acct = d.pnl.account}
    {@const val = d.pnl.valuation}
    {#if d.account_check.state === 'ACCOUNT_MISMATCH'}
      <!-- 두 쪽이 다른 토스 계좌를 읽으면 행마다의 다름은 뜻이 없다 — 이 한 줄을 맨 위에. -->
      <p class="warn strong">토스 계좌가 다름 — {d.account_check.blank_reason ?? '브로커 뷰와 실거래 집행이 서로 다른 토스 계좌를 읽음'}</p>
    {/if}
    <p class="sum">
      <button type="button" class="toggle" aria-expanded={open} onclick={() => (open = !open)}>장부</button>
      <span>보유 {counts.held}종목</span>
      <span>진행 중 주문 {counts.working}건</span>
      <span use:tip={d.pnl.basis}>실현 {acct ? moneyText(acct.realized_pnl, currency) : reasonText(d.pnl.reasons.account)}</span>
      <span use:tip={d.pnl.basis}>평가 {val?.unrealized_after_close_fees ? moneyText(val.unrealized_after_close_fees, currency) : reasonText(val?.blank_reason ?? d.pnl.reasons.valuation)}</span>
      {#if counts.differs > 0}<span class="warn">토스와 보유 다름 {counts.differs}종목</span>{/if}
      {#if counts.orderDiffers > 0}<span class="warn">토스와 주문 다름 {counts.orderDiffers}건</span>{/if}
      {#if counts.feeDiffers > 0}<span class="warn">수수료 다름 {counts.feeDiffers}건</span>{/if}
      {#if counts.reconcile > 0}<span class="warn">집행 대조 미해결 {counts.reconcile}건</span>{/if}
      {#if counts.brokerOnly > 0}<span class="dim">토스에만 있는 종목 {counts.brokerOnly}</span>{/if}
      {#if counts.notCompared > 0}<span class="dim">비교 안 한 종목 {counts.notCompared}</span>{/if}
    </p>
    {#if error}<p class="dim">다시 읽기 실패 — 앞서 읽은 장부를 보임: {error.message}</p>{/if}

    {#if open}
      {#if d.account_check.state === 'NOT_COMPARED' && d.account_check.blank_reason}<p class="dim">토스 계좌 확인 전 — {d.account_check.blank_reason}</p>{/if}
      <p class="dim">
        토스 {#if d.broker.observed_at}관측 {stamp(d.broker.observed_at)}{/if}{#if d.broker.orders_read_at} · 주문 이력 {stamp(d.broker.orders_read_at)}{/if}{#if d.broker.account_ref} · {d.broker.account_ref}{/if}{#if d.broker.blank_reason} — {d.broker.blank_reason}{/if}
      </p>

      <h4>보유 — 러너 장부와 토스</h4>
      {#if d.holdings.length === 0}
        <p class="dim">러너 장부와 토스 모두 이 시장 보유 없음</p>
      {:else}
        <div class="tbl-wrap">
          <table class="tbl m-stack">
            <thead><tr><th>종목</th><th>러너 장부</th><th>토스</th><th>맞춤</th><th>예비 손절</th></tr></thead>
            <tbody>
              {#each d.holdings as h (h.symbol ?? h.instrument_id)}
                <tr>
                  <td><span class="nm">{h.name ?? h.symbol ?? h.instrument_id}</span>{#if h.symbol}<span class="code mono">{h.symbol}</span>{/if}</td>
                  <td data-l="러너 장부">
                    {#if h.book_qty}
                      <span class="tnum">{decimalText(h.book_qty)}주</span>
                      <ul class="lots" aria-label="로트">
                        {#each h.lots as l (l.position_id)}
                          <li>
                            <span class="tnum">{decimalText(l.qty)}주 @ {decimalText(l.avg_price)}</span>
                            · <LotOrigin origin={l.origin} why={l.reasons.origin ?? null} />
                            · {#if l.economic_book}<Term domain="economicBook" code={l.economic_book} />{:else}<span use:tip={reasonText(l.reasons.economic_book)}>장부 기록 없음</span>{/if}
                            {#if l.intervention === 'HUMAN_INTERVENED'}<span class="warn"> · <Term domain="intervention" code={l.intervention} /></span>{/if}
                            {#if l.valuation?.unrealized_net} · 평가 <span class="tnum">{moneyText(l.valuation.unrealized_net, currency)}</span>{/if}
                            {#if l.realized_pnl && l.realized_pnl !== '0'} · 실현 <span class="tnum">{moneyText(l.realized_pnl, currency)}</span>{/if}
                            <span class="dim"> · {stamp(l.opened_at)}</span>
                          </li>
                        {/each}
                      </ul>
                    {:else}
                      <span class="dim">{reasonText(h.reasons.book_qty)}</span>
                    {/if}
                  </td>
                  <td data-l="토스">
                    {#if h.broker}
                      <span class="tnum">{h.broker.quantity ? `${decimalText(h.broker.quantity)}주` : '—'}{#if h.broker.avg_price} @ {decimalText(h.broker.avg_price)}{/if}</span>
                      {#if h.broker.pnl_after_cost}<span class="dim"> · 토스 평가 손익 <span class="tnum">{money(h.broker.pnl_after_cost)}</span></span>{/if}
                    {:else}
                      <span class="dim">{reasonText(h.reasons.broker)}</span>
                    {/if}
                  </td>
                  <td data-l="맞춤">
                    <span class:warn={HOLDING_DIFFERS.has(h.agreement)}><Term domain="holdingAgreement" code={h.agreement} /></span>
                    {#if h.agreement_reason}<span class="dim"> — {h.agreement_reason}</span>{/if}
                    {#if h.agreement === 'BROKER_ONLY'}<span class="dim"> — 토스 앱에서 직접 산 몫일 수 있음(러너가 관리하지 않음)</span>{/if}
                    {#each h.reconcile as r (r.reconcile_id)}
                      <p class="warn small">집행 대조 · <Term domain="reconcileState" code={r.state} /> · {stamp(r.opened_at)}<span class="dim"> — {r.detail}</span></p>
                    {/each}
                  </td>
                  <td data-l="예비 손절">
                    {#if h.backup_stop}
                      {@const s = h.backup_stop}
                      <span class:warn={s.state === 'UNKNOWN'}><Term domain="backupState" code={s.state} /></span> · 발동가 <span class="tnum">{decimalText(s.trigger)}</span> · {decimalText(s.qty)}주 · {s.expire_date}까지
                    {:else}
                      <span class="dim">{reasonText(h.reasons.backup_stop)}</span>
                    {/if}
                    {#if h.backup_outcomes === null}
                      <p class="dim small">기록 — {reasonText(h.reasons.backup_outcomes)}</p>
                    {:else}
                      {#each h.backup_outcomes as o, i (i)}
                        {@const line = backupOutcomeLine(o)}
                        <p class="small" class:warn={o.outcome === 'VANISHED' || o.outcome === 'SOLD_OUTSIDE_BOOK' || o.outcome === 'FAILED'} >{line.text}</p>
                      {/each}
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}

      <h4>주문 — 실거래 집행과 토스</h4>
      {#if d.orders === null}
        <p class="dim">{reasonText(d.reasons.orders)}</p>
      {:else if d.orders.length === 0}
        <p class="dim">실거래 집행 장부에 이 계좌 주문 없음</p>
      {:else}
        <div class="tbl-wrap">
          <table class="tbl m-stack">
            <thead><tr><th>시각</th><th>종목</th><th>구분</th><th>목적</th><th class="num">수량 · 체결</th><th class="num">가격</th><th>집행</th><th>토스</th><th>맞춤</th><th class="num">수수료 · 세금</th></tr></thead>
            <tbody>
              {#each d.orders as o (o.order_id)}
                {@const purpose = purposeOf(o.intent_id, o.side, o.purpose, o.adopted)}
                <tr class:working={o.working}>
                  <td class="tnum">{stamp(o.updated_at)}</td>
                  <td class="m-lead">{o.name ?? o.symbol ?? o.instrument_id}</td>
                  <td><Term domain="side" code={o.side} /></td>
                  <td data-l="목적">{#if purpose}{say('orderPurpose', purpose, purpose)}{:else}<span class="dim" use:tip={reasonText(o.reasons.purpose ?? o.reasons.adopted)}>—</span>{/if}</td>
                  <td class="num tnum" data-l="수량 · 체결">{decimalText(o.qty)} · {decimalText(o.filled_qty)}</td>
                  <td class="num tnum" data-l="가격">{o.limit_price ? decimalText(o.limit_price) : '시장가'}</td>
                  <td><Term domain="orderState" code={o.state} /></td>
                  <td data-l="토스">
                    {#if o.broker}
                      <Term domain="tossOrder" code={o.broker.status} />{#if o.broker.filled_quantity} · 체결 <span class="tnum">{decimalText(o.broker.filled_quantity)}</span>{/if}
                    {:else}
                      <span class="dim">{reasonText(o.reasons.broker)}</span>
                    {/if}
                  </td>
                  <td data-l="맞춤">
                    <span class:warn={ORDER_DIFFERS.has(o.agreement)}><Term domain="orderAgreement" code={o.agreement} /></span>
                    {#if o.agreement_reason}<span class="dim"> — {o.agreement_reason}</span>{/if}
                  </td>
                  <td class="num tnum" data-l="수수료 · 세금">
                    <span use:tip={`장부 = 계좌 수수료표 ${d.fee_schedule}`}>{o.booked_fee ? decimalText(o.booked_fee) : '—'}</span>
                    {#if o.broker && (o.broker.commission || o.broker.tax)}
                      <span class:warn={o.fee_differs === true}> · 토스 {o.broker.commission ? decimalText(o.broker.commission) : '—'} + {o.broker.tax ? decimalText(o.broker.tax) : '—'}{#if o.fee_differs === true} 다름{/if}</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if d.orders_ended_truncated}<p class="dim">끝난 주문은 최근 100건까지 — 진행 중 주문은 전부</p>{/if}
      {/if}

      <h4>체결</h4>
      {#if d.fills === null}
        <p class="dim">{reasonText(d.reasons.fills)}</p>
      {:else if d.fills.length === 0}
        <p class="dim">체결 없음</p>
      {:else}
        <div class="tbl-wrap">
          <table class="tbl m-stack">
            <thead><tr><th>시각</th><th>종목</th><th>구분</th><th class="num">수량</th><th class="num">가격</th><th class="num">장부 수수료</th><th>귀속</th></tr></thead>
            <tbody>
              {#each d.fills as f (f.fill_id)}
                <tr>
                  <td class="tnum">{stamp(f.occurred_at)}</td>
                  <td class="m-lead">{f.name ?? f.symbol ?? f.instrument_id}</td>
                  <td><Term domain="side" code={f.side} /></td>
                  <td class="num tnum" data-l="수량">{decimalText(f.qty)}</td>
                  <td class="num tnum" data-l="가격">{decimalText(f.price)}</td>
                  <td class="num tnum" data-l="장부 수수료">{decimalText(f.fee)}</td>
                  <td><Term domain="attribution" code={f.attribution} /></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if d.fills_truncated}<p class="dim">최근 100건까지</p>{/if}
      {/if}

      <h4>토스에만 있는 주문</h4>
      {#if d.broker_only_orders === null}
        <p class="dim">{reasonText(d.reasons.broker_only_orders)}</p>
      {:else if d.broker_only_orders.length === 0}
        <p class="dim">없음 — 토스의 최근 주문은 모두 실거래 집행이 낸 것</p>
      {:else}
        <p class="dim">실거래 집행 장부에 이 토스 주문 번호가 없음 — 토스 앱에서 직접 낸 주문, 또는 답을 잃은 우리 주문(위 주문의 확인 필요 상태 참고)</p>
        <ul class="rows">
          {#each d.broker_only_orders as t (t.order_id)}
            <li>{stamp(t.at)} · {t.name ?? t.symbol ?? '—'} · <Term domain="side" code={t.side} /> {t.quantity ? decimalText(t.quantity) : '—'} · <Term domain="tossOrder" code={t.status} />{#if t.filled_quantity && t.filled_quantity !== '0'} · 체결 {decimalText(t.filled_quantity)}{#if t.average_filled_price} @ {decimalText(t.average_filled_price)}{/if}{/if}</li>
          {/each}
        </ul>
      {/if}

      <h4>손익 — 러너 장부</h4>
      <dl class="facts">
        <div><dt>실현 손익</dt><dd class="tnum">{acct ? moneyText(acct.realized_pnl, currency) : reasonText(d.pnl.reasons.account)}</dd></div>
        <div><dt>누적 수수료</dt><dd class="tnum">{acct ? moneyText(acct.accrued_fee, currency) : reasonText(d.pnl.reasons.account)}</dd></div>
        <div><dt>평가 손익</dt><dd class="tnum">{val?.unrealized_after_close_fees ? `${moneyText(val.unrealized_after_close_fees, currency)} (가정 청산 수수료 뺀 값)` : reasonText(val?.blank_reason ?? d.pnl.reasons.valuation)}</dd></div>
        <div><dt>평가 NAV</dt><dd class="tnum">{val?.nav_mark ? moneyText(val.nav_mark, currency) : reasonText(val?.blank_reason ?? d.pnl.reasons.valuation)}{#if val?.published_at}<span class="dim"> · {stamp(val.published_at)}</span>{/if}</dd></div>
        <div><dt>기준</dt><dd class="dim">{d.pnl.basis}</dd></div>
        <div><dt>토스 실현</dt><dd class="dim">{reasonText(d.pnl.reasons.broker_realized)}</dd></div>
      </dl>

      {#each d.gaps as g (g.field)}<p class="dim">{g.reason}</p>{/each}
    {/if}
  {/if}
</div>

<style>
  .lb {
    display: grid;
    min-width: 0;
    padding-top: var(--sp-4, 4px);
  }

  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--sp-4, 4px) var(--sp-12, 12px);
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .toggle {
    all: unset;
    cursor: pointer;
    color: var(--ink);
    font-weight: 600;
  }

  .toggle::after {
    content: ' ▸';
    color: var(--ink3);
  }

  .toggle[aria-expanded='true']::after {
    content: ' ▾';
  }

  .toggle:focus-visible {
    outline: 2px solid var(--focus, var(--ink2));
    outline-offset: 2px;
  }

  h4 {
    margin: var(--sp-16, 16px) 0 var(--sp-8, 8px);
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .warn {
    color: var(--warn);
  }

  .strong {
    margin: 0 0 var(--sp-4, 4px);
    font-size: var(--fs-13);
    font-weight: 600;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  p.dim {
    margin: var(--sp-4, 4px) 0 0;
  }

  .small {
    margin: 2px 0 0;
    font-size: var(--fs-12);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    padding: 0 8px 6px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 6px 8px 6px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
  }

  .tbl tr.working td:first-child {
    font-weight: 600;
  }

  .nm {
    font-weight: 500;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lots {
    list-style: none;
    margin: 2px 0 0;
    padding: 0;
    display: grid;
    gap: 2px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .rows {
    display: grid;
    gap: 4px;
    margin: var(--sp-4, 4px) 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .facts {
    display: grid;
    margin: 0;
    max-width: 640px;
    font-size: var(--fs-12);
  }

  .facts div {
    display: grid;
    grid-template-columns: 7em minmax(0, 1fr);
    gap: var(--sp-8, 8px);
    padding: 2px 0;
  }

  .facts dt {
    color: var(--ink3);
  }

  .facts dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
  }

  .tnum {
    font-variant-numeric: tabular-nums;
  }

  /* 폰 — 글자 · 확인 문구는 그대로, 장부 펼치기만 손가락 크기(44px)로. */
  @media (max-width: 760px) {
    .toggle {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
    }
  }
</style>
