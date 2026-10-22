<script lang="ts">
  /**
   * 주문 · 체결 기록 — plan/UI.md §16 `ui.runtime_account.v1` 그대로(주문 계좌의 러너 쪽 기록 · 브로커 원장 아님). 값을 만들지 않는다.
   * 정민님 10-23: "체결한 거 뜨지도 않고 · 예약매수는 포지션 눌렀을 때 뜨게" — 그래서
   * - 걸린 예약 · 대기 매수 · 미체결 주문은 여기서 뺐다(보유 · 주문 표의 줄을 누르면 뜨는 포지션 창이 그 로트의 걸린 주문을 보인다).
   * - 체결 = 집행 장부 체결 행. 체결 행이 없는 체결 주문(증권사 일별 주문 조회로만 체결을 확인한 주문)도 주문 행의 체결 수량으로 보인다.
   * - 집행 주문 = 시각 · 종목 · 매수/매도 · 목적(의도 id 의 목적 칸) · 수량/체결 · 가격 · 상태 표. 의도 id 원문은 툴팁으로만.
   */
  import type { RuntimeAccountData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import { decimalText } from './view';
  import { NO_REASON, reasonText } from '../../blank';
  import { filledOrders, orderLine, ordersWithoutFillRows, type OrderLine } from './orderBook';

  let { d }: { d: RuntimeAccountData } = $props();

  const stampOf = (iso: string | null) => (iso && !Number.isNaN(Date.parse(iso)) ? kstStamp(iso, now.minute) : '—');
  /** 가격 글자 — 원화는 원 단위까지, 미장은 소수 둘째 자리까지(글자만 — 값은 서버 그대로). */
  function price(v: string | null): string {
    if (v === null) return '—';
    const n = Number(v);
    if (!Number.isFinite(n)) return decimalText(v);
    return d.market === 'KR' ? Math.round(n).toLocaleString('ko-KR') : n.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  }
  const purpose = (o: OrderLine) => (o.purpose ? say('orderPurpose', o.purpose, o.purpose) : '—');
  const orderTip = (o: OrderLine) => [o.brokerOrderId ? `증권사 주문번호 ${o.brokerOrderId}` : '증권사 주문번호 없음', o.intentId ? `러너 의도 ${o.intentId}` : null].filter(Boolean).join('\n');

  const orders = $derived((d.orders ?? []).map(orderLine));
  const byId = $derived(new Map(orders.map((o) => [o.key, o])));
  const filled = $derived(d.orders ? filledOrders(d.orders) : []);
  const noFillRow = $derived(d.fills ? ordersWithoutFillRows(filled, d.fills) : []);

  /** 체결 한 표 — 집행 장부 체결 행과 체결 행 없는 체결 주문을 시각 최근 순으로. */
  const fillLines = $derived.by(() => {
    const rows = (d.fills ?? []).map((f) => {
      const o = byId.get(f.order_id);
      return { key: f.fill_id, at: f.occurred_at, name: f.name ?? f.symbol ?? f.instrument_id, side: f.side, purpose: o ? purpose(o) : '—', qty: decimalText(f.qty), price: price(f.price), fee: price(f.fee), real: true, tip: o ? orderTip(o) : null };
    });
    for (const o of noFillRow) {
      rows.push({ key: `o:${o.key}`, at: o.at, name: o.name, side: o.side ?? '', purpose: purpose(o), qty: `${decimalText(o.filled ?? '0')}${o.qty && o.filled !== o.qty ? ` / ${decimalText(o.qty)}` : ''}`, price: o.limit ? `지정 ${price(o.limit)}` : '시장가', fee: '—', real: false, tip: orderTip(o) });
    }
    return rows.sort((a, b) => (b.at ?? '').localeCompare(a.at ?? ''));
  });

  const allAbsent = $derived(d.fills === null && d.orders === null);
  const absentReason = $derived([...new Set([d.book_blank_reason, d.execution_blank_reason].filter((r): r is string => !!r))].join(' · ') || NO_REASON);
</script>

<div class="book">
  {#if allAbsent}
    <p class="blank">체결 · 주문 기록 없음 — {absentReason}</p>
  {:else}
    <h3>체결 <span class="cnt tnum">{(d.fills?.length ?? 0) + noFillRow.length}건</span></h3>
    {#if d.fills === null}
      <p class="blank">{reasonText(d.execution_blank_reason)}</p>
    {:else if d.fills.length === 0 && noFillRow.length === 0}
      <p class="blank">체결 없음</p>
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>시각</th><th>종목</th><th>구분</th><th>목적</th><th class="num">수량</th><th class="num">체결가</th><th class="num">수수료</th></tr></thead>
          <tbody>
            {#each fillLines as r (r.key)}
              <tr use:tip={r.tip}>
                <td class="tnum">{stampOf(r.at)}</td>
                <td class="m-lead">{r.name}</td>
                <td class="side-{r.side}"><Term domain="side" code={r.side} /></td>
                <td>{r.purpose}</td>
                <td class="num tnum" data-l="수량">{r.qty}</td>
                <td class="num tnum" class:dim={!r.real} data-l="체결가">{r.price}</td>
                <td class="num tnum" class:dim={!r.real} data-l="수수료">{r.fee}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if noFillRow.length}
        <p class="note">체결가 · 수수료 없는 {noFillRow.length}건 = 집행 장부(execution.sqlite fills)에 체결 행이 없음 — 증권사 일별 주문 조회로 체결 수량만 확인한 주문. 가격 칸은 주문 지정가(시장가면 '시장가').</p>
      {/if}
    {/if}

    <h3>집행 주문 <span class="cnt tnum">{orders.length}건</span></h3>
    {#if d.orders === null}
      <p class="blank">{reasonText(d.execution_blank_reason)}</p>
    {:else if orders.length === 0}
      <p class="blank">주문 없음</p>
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>시각</th><th>종목</th><th>구분</th><th>목적</th><th class="num">수량 · 체결</th><th class="num">가격</th><th>상태</th></tr></thead>
          <tbody>
            {#each orders as o (o.key)}
              <tr class:off={o.state === 'REJECTED' || o.state === 'CANCELLED'} use:tip={orderTip(o)}>
                <td class="tnum">{stampOf(o.at)}</td>
                <td class="m-lead">{o.name}</td>
                <td class="side-{o.side}"><Term domain="side" code={o.side} /></td>
                <td>{purpose(o)}</td>
                <td class="num tnum" data-l="수량 · 체결">{o.qty ? decimalText(o.qty) : '—'} · {o.filled ? decimalText(o.filled) : '—'}</td>
                <td class="num tnum" data-l="가격">{o.limit ? price(o.limit) : o.kind === 'MARKET' ? '시장가' : '—'}</td>
                <td data-l="상태"><Term domain="orderState" code={o.state} /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
  <RowDefects defects={d.defects} />
</div>

<style>
  .book {
    display: grid;
    min-width: 0;
  }

  h3 {
    margin: 20px 0 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3:first-child {
    margin-top: 0;
  }

  .cnt {
    margin-left: 6px;
    font-weight: 400;
    color: var(--ink3);
  }

  .blank,
  .note {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .note {
    margin-top: 6px;
    font-size: var(--fs-12);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 8px 8px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
    white-space: nowrap;
  }

  .tbl tr.off td {
    color: var(--ink3);
  }

  .side-BUY {
    color: var(--up);
  }

  .side-SELL {
    color: var(--down);
  }

  .dim,
  .sub {
    color: var(--ink3);
  }
</style>
