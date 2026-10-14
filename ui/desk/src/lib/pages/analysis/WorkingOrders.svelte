<script lang="ts">
  /**
   * 주문 창의 미체결 주문 — 고른 계좌 · 이 종목(STAGE-BOUNDARIES §9-3 · 리드 10-15). 사람이 낸 주문의 취소 · 정정.
   *
   * - 행마다 러너 판독(사람 주문인가 · 진행 중인가 · 취소 진행 중인가)을 서버가 싣는다 — 화면은 판정하지 않는다(workingOrders.ts).
   * - 취소 = `ORDER_CANCEL`(대상 ORDER), 정정 = `ORDER_MODIFY {qty?, limit_price?}` — 둘 다 위험 증가 갈래: 다섯 축, 화면이 본 계좌
   *   revision 이 낡으면 서버가 거절한다. 보낼 수 있나는 서버 계좌 줄의 그 명령 칸만 본다(서버가 내놓기 전에는 그 까닭으로 잠김).
   * - 정정은 원주문 취소 뒤 새 주문: 확정 전에 대기 순서를 잃는다는 것과 새 주문이 거부되면 주문이 없어진다는 것을 먼저 말한다.
   *   꺼진 실거래 계좌에서 매수 정정은 새 매수가 나가지 못해(러너는 꺼진 계좌에 새 위험을 내지 않는다) 원주문만 사라지므로 잠근다.
   *   매도 정정은 관리(보호 매도)로 다시 나가 켜짐과 무관하고, 취소도 켜짐과 무관(de 78079c97a).
   * - 확정: Shadow · 모의 = 버튼, 실거래 = 밀어서 확정. 결과는 영수증(서버 phase · 러너의 처리 말)만 따른다 — 취소됐다고 미리 지우지 않는다.
   * - 사람의 익절 주문(U9): 취소 = 익절선 해제(다시 걸지 않음), 정정 = 가격만(크기는 로트 전체) — 러너가 걸린 주문을 거두고 새 선에
   *   다시 건다. 차트의 걸린 익절선을 끌면 그 주문의 정정 칸이 열리고 칸 ↔ 제안선이 같이 움직인다.
   * - 정정의 금액 재확인(D7, 리드 10-15): 원래 금액을 확인한 것이지 새 금액이 아니다 — 실거래에서 새 금액이 1억 원 이상이거나 화면이
   *   원화 금액을 정하지 못하면 한 번 더(`confirm_high_value`). 새 지정가가 오늘 제한폭 밖이면 보내기 전에 막는다.
   */
  import { onDestroy, untrack } from 'svelte';
  import { reasonText } from '../../blank';
  import { commandDesk } from '../../data/commands.svelte';
  import { newCommandId, type OrderAccount } from '../../data/commands';
  import { say } from '../../glossary';
  import CommandReceipt from '../../shell/CommandReceipt.svelte';
  import { CommandSend } from '../../shell/commandSend.svelte';
  import SlideConfirm from '../../shell/SlideConfirm.svelte';
  import { orderDraft } from './orderDraft.svelte';
  import { modifyNeedsAmountConfirm, type Market } from './orderTicket';
  import { modifyFieldsOf, offerOf, remainingOf, type WorkingOrder } from './workingOrders';

  let {
    orders,
    acct,
    liveOn,
    market,
    band,
    loaded,
  }: {
    /** 고른 계좌의 이 종목 미체결(장부 행 그대로의 순서). */
    orders: readonly WorkingOrder[];
    acct: OrderAccount | null;
    /** 실거래 계좌가 켜져 있나(실거래 집행의 상태 그대로). */
    liveOn: boolean;
    market: Market;
    /** 오늘 가격 제한폭(서버 미리보기 — 국장, 알 때만). */
    band: { upper: string; lower: string } | null;
    /** 계좌 장부를 한 번이라도 읽었나 — 아니면 "읽는 중". */
    loaded: boolean;
  } = $props();

  type Action = 'ORDER_CANCEL' | 'ORDER_MODIFY';
  const RECEIPTS = 3;

  const cmd = $derived(commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : null);
  const stateWord = (code: string) => say('orderState', code, '사전에 없는 상태');

  let pick = $state<{ intent: string; action: Action } | null>(null);
  let qty = $state('');
  let limit = $state('');
  let reason = $state('');
  let slideGen = $state(0);
  let sends = $state.raw<{ send: CommandSend; label: string }[]>([]);
  onDestroy(() => sends.forEach((s) => s.send.dispose()));
  const last = $derived(sends[0]?.send ?? null);

  const picked = $derived(pick ? (orders.find((o) => o.intent_id === pick?.intent) ?? null) : null);

  // ── 차트의 익절 옮김 제안(U9) ↔ 정정 칸 ── 끈 자리가 그 익절 주문의 정정을 열고 새 지정가를 채운다.
  $effect(() => {
    const m = orderDraft.tpMove;
    if (!m) return;
    const o = orders.find((x) => x.intent_id === m.intent_id && x.take_profit === true);
    if (!o) return;
    untrack(() => {
      if (pick?.intent !== o.intent_id || pick.action !== 'ORDER_MODIFY') {
        pick = { intent: o.intent_id, action: 'ORDER_MODIFY' };
        qty = o.qty ?? '';
      }
      if (limit !== m.price) limit = m.price;
    });
  });
  // 칸을 고치면 제안선이 따라간다(익절 주문의 정정일 때만).
  $effect(() => {
    const p = pick;
    const price = limit.trim();
    if (!p || p.action !== 'ORDER_MODIFY' || !picked?.take_profit || !(Number(price) > 0)) return;
    untrack(() => {
      const m = orderDraft.tpMove;
      if (!m || m.intent_id !== p.intent || m.price !== price) orderDraft.tpMove = { intent_id: p.intent, price };
    });
  });
  const mod = $derived(picked && pick?.action === 'ORDER_MODIFY' ? modifyFieldsOf(picked, qty, limit, band) : null);
  /** 정정의 새 금액 재확인이 필요한가(실거래 · 1억 원 이상 · 정하지 못하는 금액). */
  const amountNeeded = $derived(!!(picked && acct && mod?.ok && modifyNeedsAmountConfirm(acct.lane, market, picked, mod.fields)));
  let amountOk = $state(false);
  $effect(() => {
    // 칸 · 고른 주문이 바뀌면 금액 확인을 다시 받는다.
    void [qty, limit, pick?.intent, pick?.action];
    amountOk = false;
  });

  function choose(o: WorkingOrder, action: Action): void {
    // 다른 주문 · 다른 일을 고르면 차트의 익절 옮김 제안은 거둔다.
    if (orderDraft.tpMove && !(action === 'ORDER_MODIFY' && orderDraft.tpMove.intent_id === o.intent_id)) orderDraft.tpMove = null;
    if (pick?.intent === o.intent_id && pick.action === action) {
      pick = null;
      return;
    }
    pick = { intent: o.intent_id, action };
    qty = o.qty ?? '';
    limit = o.limit_price ?? '';
    // 끝난 앞 명령의 밀기 손잡이는 새 명령용으로 돌린다.
    if (last && (last.refused || last.receipt?.settled)) slideGen += 1;
  }

  /** 보낼 수 있나 — 러너 판독 · 서버 계좌 줄의 그 명령 칸 · 실거래 켜짐(정정) · revision · 정정 칸 · 사유. 아니면 그 한 줄. */
  const gate = $derived.by((): { ok: boolean; why: string | null } => {
    if (!pick) return { ok: false, why: null };
    if (last && last.fired && !last.refused && !last.receipt?.settled && last.unknown !== 'unavailable' && last.unknown !== 'absent') {
      return { ok: false, why: '앞 명령의 결과를 기다리는 중 — 영수증이 끝나면 다음 명령' };
    }
    if (!picked) return { ok: false, why: '고른 주문이 장부에 없음 — 끝났거나 계좌를 바꿈' };
    const offer = offerOf(picked, stateWord);
    if (!offer.ok) return offer;
    if (commandDesk.state.kind === 'off') return { ok: false, why: commandDesk.state.reason };
    if (!cmd || !acct) return { ok: false, why: '명령 표면을 아직 읽지 못함' };
    const row = acct.commands.find((c) => c.kind === pick?.action);
    if (!row) return { ok: false, why: acct.commands_blank_reason ?? '이 명령을 지금 내놓지 않음' };
    if (!row.allowed) return { ok: false, why: reasonText(row.blank_reason) };
    if (pick.action === 'ORDER_MODIFY' && picked.side === 'BUY' && acct.lane === 'LIVE' && !liveOn) {
      return { ok: false, why: '실거래 꺼짐 — 매수 정정의 새 주문이 나갈 수 없어 원주문만 취소된다: 자동매매 페이지에서 켠 뒤' };
    }
    if (acct.revision === null) return { ok: false, why: `현재 revision 값 없음 — ${reasonText(acct.revision_blank_reason)}` };
    if (mod && !mod.ok) return { ok: false, why: mod.why };
    if (amountNeeded && !amountOk) return { ok: false, why: '새 금액을 한 번 더 확인한다' };
    if (reason.trim() === '') return { ok: false, why: '사유를 적는다(원장 옆 사유 기록에 남는다)' };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  });

  function fire(): void {
    if (!gate.ok || !pick || !picked || !acct || acct.revision === null || !cmd?.csrf_token) return;
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    const verb = picked.take_profit ? (pick.action === 'ORDER_CANCEL' ? '익절선 해제' : '익절가 옮김') : pick.action === 'ORDER_CANCEL' ? '취소' : '정정';
    // 제안선은 보낸 순간 거둔다 — 걸린 익절선은 러너가 옮긴 뒤 장부를 다시 읽을 때 옮겨진다(미리 옮기지 않음).
    if (picked.take_profit) orderDraft.tpMove = null;
    sends = [{ send, label: `${verb} · ${sideWord(picked)} ${picked.qty ?? ''}주 · ${acct.account_id}` }, ...sends].slice(0, RECEIPTS);
    void send.send(cmd.csrf_token, {
      command_id: send.commandId,
      kind: pick.action,
      target: { kind: 'ORDER', id: picked.intent_id },
      expected_revision: acct.revision,
      reason: reason.trim(),
      account: acct.account_id,
      ...(pick.action === 'ORDER_MODIFY' && mod?.ok
        ? { payload: { ...mod.fields, ...(amountNeeded && amountOk ? { confirm_high_value: true as const } : {}) } }
        : {}),
    });
  }

  function sideWord(o: WorkingOrder): string {
    return o.side === 'BUY' ? '매수' : o.side === 'SELL' ? '매도' : '주문';
  }

  function priceWord(o: WorkingOrder): string {
    return o.order_kind === 'LIMIT' ? `지정가 ${o.limit_price ?? '—'}` : o.order_kind === 'MARKET' ? '시장가' : '방식 —';
  }
</script>

<section class="wo" aria-label="미체결 주문">
  <h4>미체결 · 이 계좌 이 종목{#if orders.length} {orders.length}건{/if}</h4>
  {#if !loaded}
    <p class="dim">계좌 장부를 읽는 중</p>
  {:else if orders.length === 0}
    <p class="dim">미체결 없음</p>
  {:else}
    <ul>
      {#each orders as o (o.intent_id)}
        {@const offer = offerOf(o, stateWord)}
        <li class:on={pick?.intent === o.intent_id}>
          <p class="line">
            {#if o.take_profit}<span class="tp">익절</span>{/if}
            <span class:buy={o.side === 'BUY'} class:sell={o.side === 'SELL'}>{sideWord(o)}</span>
            <b class="num">{o.qty ?? '—'}주</b> · {priceWord(o)} · 체결 <span class="num">{o.filled ?? '—'}</span>{#if o.state} · {stateWord(o.state)}{/if}
          </p>
          {#if offer.ok}
            <div class="acts">
              <button type="button" aria-pressed={pick?.intent === o.intent_id && pick.action === 'ORDER_CANCEL'} onclick={() => choose(o, 'ORDER_CANCEL')}>{o.take_profit ? '익절선 해제' : '취소'}</button>
              <button type="button" aria-pressed={pick?.intent === o.intent_id && pick.action === 'ORDER_MODIFY'} onclick={() => choose(o, 'ORDER_MODIFY')}>{o.take_profit ? '가격 옮김' : '정정'}</button>
            </div>
          {:else}
            <p class="dim">{offer.why}</p>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if pick && picked}
    <div class="panel">
      {#if pick.action === 'ORDER_CANCEL' && picked.take_profit}
        <p class="lead">익절선 해제 — 걸린 익절 주문 {picked.qty ?? '?'}주를 거두고 다시 걸지 않는다</p>
        <p class="sub">로트 · 손절 관리는 그대로. 취소가 닿기 전에 체결될 수 있다 — 결과는 영수증이 말한다</p>
      {:else if pick.action === 'ORDER_CANCEL'}
        <p class="lead">취소 — 남은 {remainingOf(picked) ?? '?'}주. 이미 체결된 {picked.filled ?? '?'}주는 그대로</p>
        <p class="sub">취소가 증권사에 닿기 전에 남은 수량이 체결될 수 있다 — 결과는 영수증이 말한다</p>
      {:else if picked.take_profit}
        <p class="lead">익절가 옮김 — 걸린 익절 주문을 거두고 새 가격에 로트 전량으로 다시 건다(러너 관리)</p>
        <p class="sub">옮기는 사이 잠깐 걸린 익절이 없고, 새 주문은 대기 순서 맨 뒤. 러너가 거부하면 원래 선 그대로</p>
        <div class="row2">
          <label class="fld">수량(주)<input class="num" value={picked.qty ?? ''} disabled title="익절 주문의 크기는 로트 전체 — 수량은 줄이기로" /></label>
          <label class="fld">새 익절가<input class="num" inputmode="decimal" bind:value={limit} /></label>
        </div>
        {#if orderDraft.tpMove}<button type="button" class="tb" onclick={() => (orderDraft.tpMove = null)}>차트 제안선 지우기</button>{/if}
      {:else}
        <p class="lead">정정 = 원주문 취소 뒤 새 주문</p>
        <p class="sub" class:warn={mod?.ok && mod.cut}>수량만 줄여도 호가 대기 순서를 잃는다(새 주문이 맨 뒤에 선다)</p>
        <p class="sub warn">새 주문이 거부되면 원주문은 이미 취소돼 이 주문은 없어진다</p>
        <div class="row2">
          <label class="fld">새 전체 수량(주)<input class="num" inputmode="numeric" bind:value={qty} /></label>
          <label class="fld">새 지정가<input class="num" inputmode="decimal" bind:value={limit} disabled={picked.order_kind !== 'LIMIT'} placeholder={picked.order_kind === 'LIMIT' ? '' : '시장가'} /></label>
        </div>
        <p class="sub">체결된 {picked.filled ?? '?'}주를 포함한 전체 수량 — 체결보다 많아야 한다</p>
      {/if}
      <label class="fld">사유<input bind:value={reason} maxlength={cmd?.limits.reason_max_chars ?? 500} placeholder={pick.action === 'ORDER_CANCEL' ? '왜 취소하는가' : '왜 정정하는가'} /></label>
      {#if amountNeeded && mod?.ok}
        <label class="check warn"><input type="checkbox" bind:checked={amountOk} /> 새 금액 확인 — {market === 'KR' ? `${mod.fields.qty ?? picked.qty}주 × ${mod.fields.limit_price ?? picked.limit_price}원 (1억 원 이상 · 또는 금액을 정하지 못함)` : '미장 주문은 원화 금액을 화면이 정하지 못해 한 번 더 확인'}</label>
      {/if}
      {#if acct?.lane === 'LIVE'}
        {#key slideGen}
          <SlideConfirm label={`실거래 ${pick.action === 'ORDER_CANCEL' ? '취소' : '정정'} · ${acct.account_id}`} enabled={gate.ok || !!last?.fired} server={last?.server ?? null} onfire={fire} />
        {/key}
      {:else}
        <button type="button" class="submit" aria-disabled={!gate.ok} onclick={fire}>{pick.action === 'ORDER_CANCEL' ? '취소 보내기' : '정정 보내기'}</button>
      {/if}
      {#if gate.why}<p class="why">{gate.why}</p>{/if}
    </div>
  {/if}

  {#each sends as s (s.send.commandId)}
    <div class="rcpt">
      <p class="dim">{s.label}</p>
      {#if s.send.refused}<p class="why">보내지 않음 — {s.send.refused.message}</p>{/if}
      {#if s.send.unknown}<p class="why">결과 미확정 — 영수증 확인 {s.send.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
      {#if s.send.receipt}<CommandReceipt receipt={s.send.receipt} compact />{/if}
    </div>
  {/each}
</section>

<style>
  .wo {
    display: grid;
    gap: 6px;
    border-top: 1px solid var(--line);
    padding-top: 7px;
  }

  h4 {
    margin: 0;
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink2);
  }

  ul {
    display: grid;
    gap: 5px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 2px 8px;
    align-items: baseline;
  }

  li > .dim {
    grid-column: 1 / -1;
  }

  li.on .line {
    color: var(--ink);
    font-weight: 600;
  }

  .line {
    margin: 0;
    color: var(--ink2);
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .buy {
    color: var(--up);
  }

  .sell {
    color: var(--down);
  }

  .num {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }

  .acts {
    display: flex;
    gap: 4px;
  }

  .tp {
    color: var(--ok, var(--ink2));
    font-weight: 600;
    margin-right: 2px;
  }

  .tb {
    font: inherit;
    font-size: var(--fs-12);
    border: 0;
    background: transparent;
    color: var(--ink2);
    cursor: pointer;
    padding: 0;
    justify-self: start;
  }

  .acts button {
    font: inherit;
    font-size: var(--fs-12);
    border: 1px solid var(--line2);
    background: transparent;
    color: var(--ink2);
    border-radius: 4px;
    padding: 1px 8px;
    cursor: pointer;
  }

  .acts button[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
    font-weight: 600;
  }

  .panel {
    display: grid;
    gap: 5px;
  }

  .lead {
    margin: 0;
    color: var(--ink);
    font-weight: 600;
  }

  .sub,
  .dim,
  .why {
    margin: 0;
    color: var(--ink3);
  }

  .warn {
    color: var(--warn);
  }

  .check {
    display: flex;
    gap: 6px;
    align-items: baseline;
  }

  .row2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .fld {
    display: grid;
    gap: 2px;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .fld input {
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--bg);
    border: 1px solid var(--line2);
    border-radius: 4px;
    padding: 4px 6px;
    min-width: 0;
  }

  .fld input.num {
    text-align: right;
  }

  .submit {
    width: 100%;
    font: inherit;
    font-size: var(--fs-13);
    font-weight: 600;
    border: 0;
    border-radius: 6px;
    padding: 7px 0;
    color: var(--s1);
    background: var(--ink);
    cursor: pointer;
  }

  .submit[aria-disabled='true'] {
    background: var(--s3, var(--s2));
    color: var(--ink3);
    cursor: not-allowed;
  }

  .rcpt {
    border-top: 1px solid var(--line);
    padding-top: 5px;
  }
</style>
