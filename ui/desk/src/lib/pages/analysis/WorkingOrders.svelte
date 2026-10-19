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
   * - 익절 주문(de ad3a37ca5): 익절선에 매수 1호가가 닿아 나간 로트 전량 지정가 매도 — 몇 초만 걸려 있다. 취소 = 그 주문만 거두고
   *   익절선은 남아 다음에 닿으면 다시 나간다(멈추려면 주문 창의 익절선 해제), 정정 = 가격만 — 그 지정가가 로트의 새 익절선.
   * - 정정의 금액 재확인(D7, 리드 10-15): 원래 금액을 확인한 것이지 새 금액이 아니다 — 실거래에서 새 금액이 1억 원 이상이거나 화면이
   *   원화 금액을 정하지 못하면 한 번 더(`confirm_high_value`). 새 지정가가 오늘 제한폭 밖이면 보내기 전에 막는다.
   * - 정정의 호가 거리(리드 10-18): 새 지정가를 서버 주문 미리보기(`ui.order_preview.v2`, 주문 문이 받는 순간 다시 재는 것과 같은 함수)에
   *   그 주문의 쪽 · 계좌로 물어 `sizing.deviation` 을 그대로 보인다. 서버가 확인을 요구하면(`deviation_confirm_required`, 주문 문의
   *   규칙) 확인 하나를 더 받고, 체크했을 때만 `confirm_deviation: true` 를 싣는다(주문 창과 같은 스위치 `SEND_CONFIRM_DEVIATION`).
   *   문턱은 서버 것 — 화면은 다시 견주지 않는다. 가격을 바꾸지 않는 정정(수량만)은 묻지 않는다.
   * - 지정가만(T2.6): 장부의 옛 시장가 주문은 그대로 "시장가"로 보이지만 정정하지 않는다(정정 = 같은 방식의 새 주문) — 취소만.
   */
  import { onDestroy } from 'svelte';
  import { reasonText } from '../../blank';
  import { commandDesk } from '../../data/commands.svelte';
  import { newCommandId, type OrderAccount } from '../../data/commands';
  import { say, term } from '../../glossary';
  import CommandReceipt from '../../shell/CommandReceipt.svelte';
  import { CommandSend } from '../../shell/commandSend.svelte';
  import SlideConfirm from '../../shell/SlideConfirm.svelte';
  import { requestJson, type RequestError } from '../../data/http';
  import { modifyNeedsAmountConfirm, priceOk, type Market } from './orderTicket';
  import { bpText, deviationText, orderPreviewPath, parseOrderPreview, type OrderPreviewEnvelope } from './orderPreview';
  import { modifyFieldsOf, modifyPayload, offerOf, remainingOf, type WorkingOrder } from './workingOrders';

  let {
    orders,
    acct,
    liveOn,
    market,
    symbol,
    band,
    loaded,
  }: {
    /** 고른 계좌의 이 종목 미체결(장부 행 그대로의 순서). */
    orders: readonly WorkingOrder[];
    acct: OrderAccount | null;
    /** 실거래 계좌가 켜져 있나(실거래 집행의 상태 그대로). */
    liveOn: boolean;
    market: Market;
    /** 이 종목의 거래소 심볼 — 정정 지정가의 호가 거리를 서버 미리보기에 묻는다. */
    symbol: string;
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

  const mod = $derived(picked && pick?.action === 'ORDER_MODIFY' ? modifyFieldsOf(picked, qty, limit, band) : null);
  /** 정정의 새 금액 재확인이 필요한가(실거래 · 1억 원 이상 · 정하지 못하는 금액). */
  const amountNeeded = $derived(!!(picked && acct && mod?.ok && modifyNeedsAmountConfirm(acct.lane, market, picked, mod.fields)));
  let amountOk = $state(false);
  $effect(() => {
    // 칸 · 고른 주문이 바뀌면 금액 확인을 다시 받는다.
    void [qty, limit, pick?.intent, pick?.action];
    amountOk = false;
  });

  // ── 정정 지정가의 호가 거리 — 서버 미리보기의 deviation 그대로(칸이 멈춘 뒤, 한 번에 하나) ──
  const PREVIEW_WAIT_MS = 250;
  const newPrice = $derived(pick?.action === 'ORDER_MODIFY' && mod?.ok && mod.fields.limit_price && priceOk(mod.fields.limit_price) ? mod.fields.limit_price : null);
  const devPath = $derived(
    picked && acct && newPrice && (picked.side === 'BUY' || picked.side === 'SELL')
      ? orderPreviewPath({
          market,
          symbol,
          account: acct.account_id,
          side: picked.side,
          price: newPrice,
          position_id: picked.side === 'SELL' && picked.position_id?.startsWith(`${acct.account_id}:`) ? picked.position_id : null,
        })
      : null,
  );
  let devAnswer = $state.raw<{ path: string; env: OrderPreviewEnvelope } | null>(null);
  let devFail = $state.raw<{ path: string; error: RequestError } | null>(null);
  let inFlight: string | null = null;
  let queued: string | null = null;
  let alive = true;
  onDestroy(() => (alive = false));
  function askDeviation(path: string): void {
    if (inFlight !== null) {
      queued = path;
      return;
    }
    inFlight = path;
    void requestJson(path, { method: 'GET' }, parseOrderPreview).then((got) => {
      inFlight = null;
      if (!alive) return;
      if (got.ok) devAnswer = { path, env: got.value };
      else devFail = { path, error: got.error };
      const next = queued;
      queued = null;
      if (next !== null && next !== path) askDeviation(next);
    });
  }
  $effect(() => {
    const path = devPath;
    if (!path) return;
    const timer = setTimeout(() => askDeviation(path), PREVIEW_WAIT_MS);
    return () => clearTimeout(timer);
  });
  /** 지금 새 지정가에 대한 서버 답(sizing — 호가 거리만 쓴다). */
  const devNow = $derived(devPath && devAnswer?.path === devPath ? devAnswer.env.data.sizing : null);
  const devFailNow = $derived(devPath && devFail?.path === devPath ? devFail.error : null);
  /** 서버가 정정에 확인을 요구하나 — needs_confirm, 또는 거리를 잴 수 없음(주문 문 DESK_ORDER_CONFIRM_REQUIRED 와 같은 규칙), 또는 답을 못 받음. */
  // 서버 `deviation_confirm_required`(주문 문 자신의 규칙 — 정정도 같다) 그대로. 답을 못 받았을 때만 창이 확인을 받는다.
  const devNeeded = $derived(devPath === null ? false : devNow ? devNow.deviation_confirm_required === true : devFailNow !== null);

  /** 서버 거부 코드 → 사유 레지스트리 말 + 서버 문장(예: DESK_ORDER_MODIFY_NOT_LIMIT · DESK_ORDER_CONFIRM_REQUIRED). */
  function refusalText(e: { code: string; message: string }): string {
    const t = term('orderRefusal', e.code);
    return t?.known && t.text !== e.message ? `${t.text} — ${e.message}` : e.message;
  }
  let devOk = $state(false);
  $effect(() => {
    // 새 지정가 · 고른 주문이 바뀌면 호가 거리 확인을 다시 받는다.
    void [limit, pick?.intent, pick?.action];
    devOk = false;
  });

  function choose(o: WorkingOrder, action: Action): void {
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
    if (devPath && !devNow && !devFailNow) return { ok: false, why: '새 지정가의 호가 거리를 서버에 묻는 중' };
    if (devNeeded && !devOk) return { ok: false, why: '새 지정가를 한 번 더 확인한다 — 최우선 호가에서 멀다' };
    if (amountNeeded && !amountOk) return { ok: false, why: '새 금액을 한 번 더 확인한다' };
    if (reason.trim() === '') return { ok: false, why: '사유를 적는다(원장 옆 사유 기록에 남는다)' };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  });

  function fire(): void {
    if (!gate.ok || !pick || !picked || !acct || acct.revision === null || !cmd?.csrf_token) return;
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    const verb = picked.take_profit ? (pick.action === 'ORDER_CANCEL' ? '익절 주문 취소' : '익절선 옮김') : pick.action === 'ORDER_CANCEL' ? '취소' : '정정';
    sends = [{ send, label: `${verb} · ${sideWord(picked)} ${picked.qty ?? ''}주 · ${acct.account_id}` }, ...sends].slice(0, RECEIPTS);
    void send.send(cmd.csrf_token, {
      command_id: send.commandId,
      kind: pick.action,
      target: { kind: 'ORDER', id: picked.intent_id },
      expected_revision: acct.revision,
      reason: reason.trim(),
      account: acct.account_id,
      ...(pick.action === 'ORDER_MODIFY' && mod?.ok
        ? { payload: modifyPayload(mod.fields, { highValue: amountNeeded && amountOk, deviation: devNeeded && devOk }) }
        : {}),
    });
  }

  // ── 두 단계 취소(정민님 10-19 "주문 넣고 취소가 없음" · BRIEF §2) — Shadow · 모의 계좌: [취소] → [그대로] / [취소 확정]을 누르면 바로
  // `ORDER_CANCEL`(대상 ORDER · 계좌 revision · 사유 = 데스크 취소). 실거래 계좌는 밀어서 확정(아래 칸) 그대로. 거부는 서버 사유. ──
  const QUICK_REASON = '데스크 취소';
  let armed = $state<string | null>(null);
  let quickWhy = $state<{ intent: string; why: string } | null>(null);
  const quick = $derived(acct !== null && acct.lane !== 'LIVE');

  /** 한 번 누름 취소를 보낼 수 있나 — 칸 확정과 같은 검사에서 사유 · 정정 칸만 뺀 것. */
  function cancelGate(o: WorkingOrder): { ok: boolean; why: string | null } {
    if (last && last.fired && !last.refused && !last.receipt?.settled && last.unknown !== 'unavailable' && last.unknown !== 'absent') {
      return { ok: false, why: '앞 명령의 결과를 기다리는 중' };
    }
    const offer = offerOf(o, stateWord);
    if (!offer.ok) return offer;
    if (commandDesk.state.kind === 'off') return { ok: false, why: commandDesk.state.reason };
    if (!cmd || !acct) return { ok: false, why: '명령 표면을 아직 읽지 못함' };
    const row = acct.commands.find((c) => c.kind === 'ORDER_CANCEL');
    if (!row) return { ok: false, why: acct.commands_blank_reason ?? '이 명령을 지금 내놓지 않음' };
    if (!row.allowed) return { ok: false, why: reasonText(row.blank_reason) };
    if (acct.revision === null) return { ok: false, why: `현재 revision 값 없음 — ${reasonText(acct.revision_blank_reason)}` };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  }

  function quickCancel(o: WorkingOrder): void {
    quickWhy = null;
    if (armed !== o.intent_id) {
      armed = o.intent_id;
      return;
    }
    armed = null;
    const g = cancelGate(o);
    if (!g.ok || !acct || acct.revision === null || !cmd?.csrf_token) {
      quickWhy = { intent: o.intent_id, why: g.why ?? '보낼 수 없음' };
      return;
    }
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    sends = [{ send, label: `${o.take_profit ? '익절 주문 취소' : '취소'} · ${sideWord(o)} ${o.qty ?? ''}주 · ${acct.account_id}` }, ...sends].slice(0, RECEIPTS);
    void send.send(cmd.csrf_token, {
      command_id: send.commandId,
      kind: 'ORDER_CANCEL',
      target: { kind: 'ORDER', id: o.intent_id },
      expected_revision: acct.revision,
      reason: QUICK_REASON,
      account: acct.account_id,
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
              {#if quick}
                <!-- 두 단계(정민님 10-19 BRIEF §2): [취소] → [그대로] [취소 확정]. 실거래는 아래 밀어서 확정. -->
                {#if armed === o.intent_id}
                  <button type="button" class="keep" onclick={() => (armed = null)}>그대로</button>
                  <button type="button" class="go" aria-label="{sideWord(o)} {o.qty ?? ''}주 취소 확정" onclick={() => quickCancel(o)}>취소 확정</button>
                {:else}
                  <button type="button" onclick={() => quickCancel(o)}>{o.take_profit ? '이번 주문 취소' : '취소'}</button>
                {/if}
              {:else}
                <button type="button" aria-pressed={pick?.intent === o.intent_id && pick.action === 'ORDER_CANCEL'} onclick={() => choose(o, 'ORDER_CANCEL')}>{o.take_profit ? '이번 주문 취소' : '취소'}</button>
              {/if}
              {#if o.order_kind === 'LIMIT'}
                <button type="button" aria-pressed={pick?.intent === o.intent_id && pick.action === 'ORDER_MODIFY'} onclick={() => choose(o, 'ORDER_MODIFY')}>{o.take_profit ? '가격 옮김' : '정정'}</button>
              {/if}
            </div>
          {:else}
            <p class="dim">{offer.why}</p>
          {/if}
          {#if quickWhy?.intent === o.intent_id}<p class="why">보내지 않음 — {quickWhy.why}</p>{/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if pick && picked}
    <div class="panel">
      {#if pick.action === 'ORDER_CANCEL' && picked.take_profit}
        <p class="lead">이번 익절 주문만 거둠 — {picked.qty ?? '?'}주</p>
        <p class="sub warn">익절선은 남아 매수 1호가가 다시 닿으면 또 나간다 — 멈추려면 주문 창의 익절선 해제</p>
        <p class="sub">취소가 닿기 전에 체결될 수 있다 — 결과는 영수증이 말한다</p>
      {:else if pick.action === 'ORDER_CANCEL'}
        <p class="lead">취소 — 남은 {remainingOf(picked) ?? '?'}주. 이미 체결된 {picked.filled ?? '?'}주는 그대로</p>
        <p class="sub">취소가 증권사에 닿기 전에 남은 수량이 체결될 수 있다 — 결과는 영수증이 말한다</p>
      {:else if picked.take_profit}
        <p class="lead">익절선 옮김 — 이 주문의 새 지정가가 로트의 새 익절선이 된다(러너가 적용)</p>
        <p class="sub">나가 있던 주문은 러너가 새 선으로 다시 낸다. 러너가 거부하면 원래 선 그대로</p>
        <div class="row2">
          <label class="fld">수량(주)<input class="num" value={picked.qty ?? ''} disabled title="익절 주문의 크기는 로트 전체 — 수량은 줄이기로" /></label>
          <label class="fld">새 익절가<input class="num" inputmode="decimal" bind:value={limit} /></label>
        </div>
      {:else}
        <p class="lead">정정 = 원주문 취소 뒤 새 주문</p>
        <p class="sub" class:warn={mod?.ok && mod.cut}>수량만 줄여도 호가 대기 순서를 잃는다(새 주문이 맨 뒤에 선다)</p>
        <p class="sub warn">새 주문이 거부되면 원주문은 이미 취소돼 이 주문은 없어진다</p>
        <div class="row2">
          <label class="fld">새 전체 수량(주)<input class="num" inputmode="numeric" bind:value={qty} /></label>
          <label class="fld">새 지정가<input class="num" inputmode="decimal" bind:value={limit} /></label>
        </div>
        <p class="sub">체결된 {picked.filled ?? '?'}주를 포함한 전체 수량 — 체결보다 많아야 한다</p>
      {/if}
      {#if devPath}
        {#if devNow?.deviation}
          <p class="sub" class:warn={devNow.deviation_confirm_required === true}>새 지정가 호가 거리 — {deviationText(devNow.deviation)}</p>
          {#if devNow.deviation.note}<p class="sub">{devNow.deviation.note}</p>{/if}
        {:else if devNow}
          <p class="sub">새 지정가 호가 거리 — {reasonText(devNow.deviation_blank_reason)}</p>
        {:else if devFailNow}
          <p class="why">새 지정가 호가 거리를 받지 못함 — {devFailNow.message}</p>
        {:else}
          <p class="sub">새 지정가의 호가 거리를 서버에 묻는 중</p>
        {/if}
        {#if devNeeded}
          <label class="check warn"
            ><input type="checkbox" bind:checked={devOk} />
            {#if devNow?.deviation}새 지정가 확인 — 최우선 호가에서 서버 문턱({bpText(devNow.deviation.confirm_at.bp)} 또는 {devNow.deviation.confirm_at.ticks}틱) 넘게 떨어짐{:else if devNow}새 지정가 확인 — 호가를 읽지 못해 서버가 거리를 재지 못함{:else}새 지정가 확인 — 서버 답을 받지 못해 호가와의 거리를 보지 못함{/if}</label
          >
        {/if}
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
      {#if s.send.refused}<p class="why">보내지 않음 — {refusalText(s.send.refused)}</p>{/if}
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

  /* 취소 확정 = 하락(취소) 색 면, 그대로 = 기본 — 확정 단계가 한눈에. */
  .acts button.go {
    border-color: var(--down);
    background: var(--down);
    color: #fff;
    font-weight: 600;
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
