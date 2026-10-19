<script lang="ts">
  /**
   * 보유 관리 창의 걸린 주문(정민님 10-19 "주문 넣고 취소가 없음") — 그 로트 계좌의 이 종목 미체결을 주문 창과 같은 부품(WorkingOrders —
   * 취소 · 정정, 서버 판독 · 계좌 revision · 거부 사유 그대로)으로. 계좌 장부(`ui.runtime_account.v1`)와 명령 표면(주문 계좌 줄)은 서버 것.
   */
  import { commandDesk } from '../../data/commands.svelte';
  import type { OrderAccount } from '../../data/commands';
  import { requestJson, type RequestError } from '../../data/http';
  import { parseRuntimeAccount, type RuntimeAccountEnvelope } from '../../data/runtime';
  import { accountPath } from '../auto/paper';
  import type { Market } from './orderTicket';
  import WorkingOrders from './WorkingOrders.svelte';
  import { workingOrderOf, type WorkingOrder } from './workingOrders';

  let { market, account, instrument, symbol }: { market: Market; account: string; instrument: string; symbol: string } = $props();

  /** 장부를 다시 읽는 박자(주문 창이 펼쳐졌을 때와 같은 빠르기). */
  const BOOK_MS = 5_000;

  $effect(() => commandDesk.demand('holding-orders'));

  let book = $state.raw<RuntimeAccountEnvelope | null>(null);
  let fail = $state.raw<RequestError | null>(null);
  $effect(() => {
    const id = account;
    let alive = true;
    const load = () =>
      void requestJson(accountPath(market, id), { method: 'GET' }, parseRuntimeAccount).then((got) => {
        if (!alive) return;
        if (got.ok) {
          book = got.value;
          fail = null;
        } else fail = got.error;
      });
    load();
    const timer = setInterval(load, BOOK_MS);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  });

  const acct = $derived<OrderAccount | null>(
    commandDesk.state.kind === 'ready' ? (commandDesk.state.env.data.order_accounts.find((a) => a.market === market && a.account_id === account) ?? null) : null,
  );
  const orders = $derived<WorkingOrder[]>(
    (book?.data.open_orders ?? [])
      .filter((o) => typeof o.instrument_id === 'string' && o.instrument_id === instrument)
      .map(workingOrderOf)
      .filter((o): o is WorkingOrder => o !== null),
  );
</script>

{#if fail && !book}
  <p class="why">계좌 장부를 읽지 못함 — {fail.message}</p>
{:else}
  <!-- 실거래 켜짐(매수 정정만 가름)은 이 창이 읽지 않는다 — 꺼짐으로 두어 실거래 매수 정정은 주문 창에서. 취소는 켜짐과 무관. -->
  <WorkingOrders {orders} {acct} liveOn={false} {market} {symbol} band={null} loaded={book !== null} />
{/if}

<style>
  .why {
    font-size: var(--fs-12);
    color: var(--warn);
  }
</style>
