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
  import { decimalText } from './view';
  import { NO_REASON, reasonText } from '../../blank';
  import { filledOrders, orderLine, ordersWithoutFillRows, type OrderLine } from './orderBook';
  import Sheet from '../../shell/Sheet.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { phone } from './phone.svelte';
  import { fact } from './phoneFact';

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
      return { key: f.fill_id, at: f.occurred_at, name: f.name ?? f.symbol ?? f.instrument_id, side: f.side, purpose: o ? purpose(o) : '—', qty: decimalText(f.qty), shares: `${decimalText(f.qty)}주`, price: price(f.price), fee: price(f.fee), real: true, tip: o ? orderTip(o) : null };
    });
    for (const o of noFillRow) {
      // 체결 행 없이 증권사 일별 주문 조회로 체결 수량만 확인한 주문 — 가격 칸은 주문 가격(지정가 · 시장가), 수수료 칸은 비운다(사유는 줄 툴팁).
      rows.push({ key: `o:${o.key}`, at: o.at, name: o.name, side: o.side ?? '', purpose: purpose(o), qty: `${decimalText(o.filled ?? '0')}${o.qty && o.filled !== o.qty ? ` (주문 ${decimalText(o.qty)})` : ''}`, shares: `${decimalText(o.filled ?? '0')}주${o.qty && o.filled !== o.qty ? ` (주문 ${decimalText(o.qty)}주)` : ''}`, price: o.limit ? `지정 ${price(o.limit)}` : '시장가', fee: '', real: false, tip: [orderTip(o), '체결가 · 수수료 기록 없음 — 증권사 주문 조회로 체결 수량만 확인'].join('\n') });
    }
    return rows.sort((a, b) => (b.at ?? '').localeCompare(a.at ?? ''));
  });

  // ── 폰(정민님 10-26 폰 문법): 체결 = 종목 | 체결가, 회색 줄 = 시각 · 매수/매도 · 목적, 작은 줄 = 수량. 주문 = 종목 | 체결 / 주문,
  //    작은 줄 = 상태. 나머지 칸(수수료 · 가격 · 번호)은 시트 — 증권사 주문번호 · 의도 id 는 시트에서도 툴팁에만.
  const sideWord = (side: string | null) => (side ? say('side', side) : '구분 없음');
  const lineOf = (at: string | null, side: string | null, purposeText: string) => [stampOf(at), sideWord(side), purposeText !== '—' ? purposeText : null].filter(Boolean).join(' · ');
  const filledText = (o: OrderLine) => `${o.filled ? decimalText(o.filled) : '0'} / ${o.qty ? `${decimalText(o.qty)}주` : '—'}`;
  const orderPrice = (o: OrderLine) => (o.limit ? price(o.limit) : o.kind === 'MARKET' ? '시장가' : null);

  let sel = $state<{ kind: 'fill' | 'order'; key: string } | null>(null);
  let selOpen = $state(false);
  function openRow(kind: 'fill' | 'order', key: string) {
    sel = { kind, key };
    selOpen = true;
  }
  const sheet = $derived.by((): { title: string; value: string; facts: Fact[] } | null => {
    if (sel === null) return null;
    if (sel.kind === 'fill') {
      const key = sel.key;
      const r = fillLines.find((x) => x.key === key);
      if (!r) return null;
      return {
        title: r.name,
        value: r.price,
        facts: [
          fact('시각', r.at ? stampOf(r.at) : null, '시각 없음', r.tip),
          fact('구분', sideWord(r.side)),
          fact('목적', r.purpose !== '—' ? r.purpose : null, '목적 기록 없음'),
          fact('수량', r.shares),
          r.real ? fact('체결가', r.price) : fact('주문 가격', r.price, null, '체결가 기록 없음 — 증권사 주문 조회로 체결 수량만 확인'),
          fact('수수료', r.fee || null, '체결가 · 수수료 기록 없음(증권사 주문 조회로 체결 수량만 확인)'),
        ],
      };
    }
    const o = byId.get(sel.key);
    if (!o) return null;
    return {
      title: o.name,
      value: filledText(o),
      facts: [
        fact('시각', o.at ? stampOf(o.at) : null, '시각 없음', orderTip(o)),
        fact('구분', sideWord(o.side)),
        fact('목적', o.purpose ? purpose(o) : null, '목적 기록 없음'),
        fact('체결 / 주문', filledText(o)),
        fact('가격', orderPrice(o), '가격 기록 없음'),
        fact('상태', o.state ? say('orderState', o.state) : null, '상태 기록 없음'),
      ],
    };
  });

  const allAbsent = $derived(d.fills === null && d.orders === null);
  const absentReason = $derived([...new Set([d.book_blank_reason, d.execution_blank_reason].filter((r): r is string => !!r))].join(' · ') || NO_REASON);
</script>

<div class="book">
  {#if allAbsent}
    <p class="blank" use:tip={absentReason}>체결 · 주문 기록을 읽지 못함</p>
  {:else}
    <h3>체결 <span class="cnt tnum">{(d.fills?.length ?? 0) + noFillRow.length}건</span></h3>
    {#if d.fills === null}
      <p class="blank" use:tip={reasonText(d.execution_blank_reason)}>체결 기록을 읽지 못함</p>
    {:else if d.fills.length === 0 && noFillRow.length === 0}
      <p class="blank">체결 없음</p>
    {:else if phone.current}
      <ul class="plist" aria-label="체결">
        {#each fillLines as r (r.key)}
          <li><PhoneRow title={r.name} line={lineOf(r.at, r.side, r.purpose)} value={r.price} note="{r.shares}{r.real ? '' : ' · 체결가 기록 없음'}" label="{r.name} 체결 자세히" onopen={() => openRow('fill', r.key)} /></li>
        {/each}
      </ul>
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
                {#if r.fee}<td class="num tnum" data-l="수수료">{r.fee}</td>{:else}<td class="num"></td>{/if}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}

    <h3>주문 <span class="cnt tnum">{orders.length}건</span></h3>
    {#if d.orders === null}
      <p class="blank" use:tip={reasonText(d.execution_blank_reason)}>주문 기록을 읽지 못함</p>
    {:else if orders.length === 0}
      <p class="blank">주문 없음</p>
    {:else if phone.current}
      <ul class="plist" aria-label="주문">
        {#each orders as o (o.key)}
          <li><PhoneRow title={o.name} line={lineOf(o.at, o.side, purpose(o))} value={filledText(o)} note={o.state ? say('orderState', o.state) : null} label="{o.name} 주문 자세히" onopen={() => openRow('order', o.key)} /></li>
        {/each}
      </ul>
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>시각</th><th>종목</th><th>구분</th><th>목적</th><th class="num">체결 / 주문</th><th class="num">가격</th><th>상태</th></tr></thead>
          <tbody>
            {#each orders as o (o.key)}
              <tr class:off={o.state === 'REJECTED' || o.state === 'CANCELLED'} use:tip={orderTip(o)}>
                <td class="tnum">{stampOf(o.at)}</td>
                <td class="m-lead">{o.name}</td>
                <td class="side-{o.side}"><Term domain="side" code={o.side} /></td>
                <td>{purpose(o)}</td>
                <td class="num tnum" data-l="체결 / 주문">{o.filled ? decimalText(o.filled) : '0'} / {o.qty ? `${decimalText(o.qty)}주` : '—'}</td>
                <td class="num tnum" data-l="가격">{o.limit ? price(o.limit) : o.kind === 'MARKET' ? '시장가' : '—'}</td>
                <td data-l="상태"><Term domain="orderState" code={o.state} /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
  {#if phone.current}
    <Sheet open={selOpen && sheet !== null} onclose={() => (selOpen = false)} label="{sheet?.title ?? '기록'} 자세히">
      {#snippet head()}
        {#if sheet}
          <div class="sh-head">
            <span class="sh-t">{sheet.title}</span>
            <span class="sh-v tnum">{sheet.value}</span>
          </div>
        {/if}
      {/snippet}
      {#if sheet}
        <div class="psheet">
          <FactList label="{sheet.title} 자세히" facts={sheet.facts} />
        </div>
      {/if}
    </Sheet>
  {/if}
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

  .blank {
    margin: 0;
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

  /* 폰(정민님 10-26 폰 문법) — 체결 · 주문 한 건 한 행(PhoneRow) + 시트. */
  @media (max-width: 760px) {
    .plist {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      min-width: 0;
      margin: 0;
      padding: 0;
      list-style: none;
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
      min-width: 0;
    }

    .sh-t {
      min-width: 0;
      font-size: 19px;
      font-weight: 600;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sh-v {
      margin-left: auto;
      font-size: 19px;
      font-weight: 600;
      white-space: nowrap;
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }

    /* 공용 FactList 의 이름 칸이 긴 사유 문장에 눌려 글자 하나씩 세로로 접히지 않게 — 이름 칸은 제 폭, 줄바꿈은 값 칸에서. */
    .psheet :global(.fact > dt) {
      flex: none;
    }
  }
</style>
