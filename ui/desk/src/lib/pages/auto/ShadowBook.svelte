<script lang="ts">
  /**
   * Shadow 가상 장부 — plan/UI.md §16 `ui.runtime_account.v1` 그대로(브로커 계좌 아님 · 주문 없음). 2026-09-26 대표님 결정으로
   * 계좌 페이지(§5.5 = Toss 실계좌)에서 자동매매 · 포트폴리오로 옮겼다. 러너가 믿는 장부의 예약 · 대기 매수 · 주문 · 체결 원문을
   * 그린다(값을 만들지 않는다). 자본은 시장별로만 — 한 번에 한 시장 계좌.
   */
  import type { BookRow, RuntimeAccountData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import Term from '../../widgets/Term.svelte';
  import LotOrigin from '../../shell/LotOrigin.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import { decimalText } from './view';
  import { NO_REASON, reasonText } from '../../blank';

  let { d }: { d: RuntimeAccountData } = $props();

  function cell(row: BookRow, key: string): string {
    const v = row[key];
    if (v === null || v === undefined) return '—';
    return typeof v === 'string' || typeof v === 'number' ? String(v) : '—';
  }

  /** 러너 행의 시각 열(서버가 RFC3339 UTC 로 바꿔 보낸 `*_at`). */
  function atStamp(row: BookRow, key: string): string {
    const v = row[key];
    return typeof v === 'string' && !Number.isNaN(Date.parse(v)) ? kstStamp(v, now.minute) : '—';
  }

  function nameOf(row: BookRow): string {
    const name = row.name;
    const symbol = row.symbol;
    return typeof name === 'string' ? name : typeof symbol === 'string' ? symbol : cell(row, 'instrument_id');
  }

  /** 장부·체결 원천이 모두 없으면 네 칸이 같은 사유를 되풀이한다 — 한 줄로 접는다(plan/UI.md §25 D1). */
  const allAbsent = $derived(d.lots === null && d.reservations === null && d.fills === null && d.orders === null);
  const absentReason = $derived(
    [...new Set([d.book_blank_reason, d.execution_blank_reason].filter((r): r is string => !!r))].join(' · ') || NO_REASON,
  );
</script>

<div class="book">
  {#if allAbsent}
    <p class="blank">보유 로트 · 예약 · 체결 · 주문 없음 — {absentReason}</p>
  {:else}
    <h3>보유 로트</h3>
    {#if d.lots === null}
      <p class="blank">{reasonText(d.book_blank_reason)}</p>
    {:else if d.lots.length === 0}
      <p class="blank">보유 로트 없음</p>
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>종목</th><th>연 쪽</th><th class="num">수량</th><th class="num">평단</th><th>전략</th><th>셋업</th><th>진입</th></tr></thead>
          <tbody>
            {#each d.lots as l (l.position_id)}
              <tr>
                <td><span class="nm">{l.name ?? l.symbol ?? l.instrument_id}</span>{#if l.symbol}<span class="code mono">{l.symbol}</span>{/if}</td>
                <td><LotOrigin origin={l.origin} why={l.origin_blank_reason} /></td>
                <td class="num tnum" data-l="수량">{decimalText(l.qty)}</td>
                <td class="num tnum" data-l="평단">{decimalText(l.avg_price)}</td>
                <td>{l.strategy} <span class="dim">{l.package_version}</span></td>
                <td class="mono dim">{l.scenario_id} · {l.scenario_revision}</td>
                <td class="tnum" data-l="진입">{l.opened_at ? kstStamp(l.opened_at, now.minute) : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}

    <h3>예약 · 대기 매수 · 러너가 믿는 주문</h3>
    {#if d.reservations === null}
      <p class="blank">{reasonText(d.book_blank_reason)}</p>
    {:else}
      <ul class="rows">
        {#each d.reservations as r, i (i)}
          <li>예약 <span class="mono">{cell(r, 'reservation_id')}</span> · <Term domain="reservation" code={cell(r, 'state')} /> · <Term domain="reservation" code={cell(r, 'reservation_class')} /> · {decimalText(cell(r, 'amount'))} {cell(r, 'currency')} · 만료 {atStamp(r, 'expires_at')}</li>
        {/each}
        {#each d.pending_buys ?? [] as r, i (i)}
          <li>대기 매수 {nameOf(r)} · 수량 {decimalText(cell(r, 'qty'))} · <span class="mono">{cell(r, 'intent_id')}</span> · {atStamp(r, 'created_at')}</li>
        {/each}
        {#each d.open_orders ?? [] as r, i (i)}
          <li>주문 {nameOf(r)} · <Term domain="side" code={cell(r, 'side')} /> {decimalText(cell(r, 'qty'))} · <Term domain="orderState" code={cell(r, 'state')} /> · <span class="mono">{cell(r, 'intent_id')}</span></li>
        {/each}
      </ul>
      {#if d.reservations.length === 0 && (d.pending_buys?.length ?? 0) === 0 && (d.open_orders?.length ?? 0) === 0}<p class="blank">진행 중인 예약·대기 매수·주문 없음</p>{/if}
    {/if}

    <h3>체결</h3>
    {#if d.fills === null}
      <p class="blank">{reasonText(d.execution_blank_reason)}</p>
    {:else if d.fills.length === 0}
      <p class="blank">체결 없음</p>
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>시각</th><th>종목</th><th>구분</th><th class="num">수량</th><th class="num">가격</th><th class="num">수수료</th><th>귀속</th></tr></thead>
          <tbody>
            {#each d.fills as f (f.fill_id)}
              <tr>
                <td class="tnum">{f.occurred_at ? kstStamp(f.occurred_at, now.minute) : '—'}</td>
                <td class="m-lead">{f.name ?? f.symbol ?? f.instrument_id}</td>
                <td><Term domain="side" code={f.side} /></td>
                <td class="num tnum" data-l="수량">{decimalText(f.qty)}</td>
                <td class="num tnum" data-l="가격">{decimalText(f.price)}</td>
                <td class="num tnum" data-l="수수료">{decimalText(f.fee)}</td>
                <td><Term domain="attribution" code={f.attribution} /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}

    <h3>집행 주문</h3>
    {#if d.orders === null}
      <p class="blank">{reasonText(d.execution_blank_reason)}</p>
    {:else if d.orders.length === 0}
      <p class="blank">주문 없음</p>
    {:else}
      <ul class="rows">
        {#each d.orders as o, i (i)}
          <li>{nameOf(o)} · <Term domain="side" code={cell(o, 'side')} /> {decimalText(cell(o, 'qty'))} (체결 {decimalText(cell(o, 'filled_qty'))}) · <Term domain="orderState" code={cell(o, 'state')} /> · <Term domain="execMode" code={cell(o, 'execution_mode')} /> · <span class="mono">{cell(o, 'order_id')}</span></li>
        {/each}
      </ul>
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

  .blank,
  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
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
  }

  .nm {
    font-weight: 500;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rows {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
