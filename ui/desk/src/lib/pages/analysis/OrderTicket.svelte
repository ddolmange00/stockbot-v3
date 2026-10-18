<script lang="ts">
  /**
   * 주문 창(STAGE-BOUNDARIES §9-6 · P-15, 정민님 D6 B · D7 가 · D8 가) — 종목분석 위에 떠 있는 창. 머리를 잡고 옮기면 그 자리를 기억하고,
   * 접으면 "주문 · 종목 · 미체결 n" 알약으로 줄어든다.
   *
   * - 계좌 = 명령 표면의 주문 계좌(Shadow · 모의 KIS · 실거래 토스, 이 시장 것). 실거래 계좌는 켜기 상태를 실거래 집행이 적은 그대로 보이고,
   *   꺼져 있으면 확정이 잠긴다(켜기는 자동매매 페이지).
   * - 매수 = 신규 진입(손절선 필수 — 러너 시나리오의 손절 자리로 미리 채움), 매도 = 보유 로트의 줄이기 · 청산.
   * - 지정가 · 손절 · 익절은 차트의 선과 함께 움직인다(D8 가 — 선을 끌면 칸이, 칸을 고치면 선이).
   * - 확정: Shadow · 모의 = 버튼 한 번, 실거래 = 밀어서 확정 + 1억 원 이상(또는 금액을 화면이 모르는 주문)은 금액 한 번 더(D7 가).
   * - 호가 단위 · 가격 제한폭 · 한 번 체결의 수수료 · 증권사 주문가능은 서버 미리보기(`ui.order_preview.v1` — 러너 · 사전 검사와 같은
   *   계산) 값 그대로, 칸을 고칠 때마다(잠깐 멈춘 뒤) 다시 묻는다. 매도가능은 보유 로트마다의 수량(러너가 로트별로 줄인다). 토스 계좌의
   *   증권사 한도는 아직 조회가 없어 그 칸만 "서버 값 대기".
   * - 보낼 수 있나는 명령 표면의 계좌 줄(서버 `allowed`)만 본다. 보낸 뒤 영수증은 서버 phase 만 따른다.
   * - 손절 올림(§9-3 STOP_RAISE, U8): 차트의 보유 손절선(그 로트에서 러너가 지키는 손절)을 끌면 올림 제안이 생긴다. 지금 손절 이하면
   *   보내기 전에 그 까닭으로 막고(올리기만), 위험 축소라 낡은 revision 도 통과한다. 원래 선은 러너가 적용을 확인한 뒤 장부를 다시
   *   읽을 때 옮겨진다(미리 옮기지 않는다). 서버가 이 명령을 내놓기 전에는 그 까닭과 함께 잠긴다.
   * - 추가 매수(§9-3 ADD): 매수에서 보유 로트를 고르면 그 로트에 더 산다(대상 = 로트, revision = 로트 state_revision). 정민님 교정
   *   (10-15): 평단 아래도 되고, 지정가가 그 로트의 손절(무효화선) 이하면 러너가 거부한다(BELOW_INVALIDATION) — 칸에서 이미 보이면 보내기
   *   전에 말한다. 사람의 추가 매수는 그 로트의 위험 예산을 늘린다.
   * - 미체결(§9-3, 리드 10-15): 고른 계좌 장부의 이 종목 주문 — 사람이 낸 진행 중 주문만 취소 · 정정(러너 판독 그대로,
   *   WorkingOrders.svelte). 정정은 원주문 취소 뒤 새 주문이라 확정 전에 그 대가를 먼저 말한다.
   */
  import { onDestroy, untrack } from 'svelte';
  import { reasonText } from '../../blank';
  import { commandDesk } from '../../data/commands.svelte';
  import { newCommandId, type OrderAccount } from '../../data/commands';
  import { requestJson } from '../../data/http';
  import { parseRuntimeAccount, type LotRow, type RuntimeAccountEnvelope } from '../../data/runtime';
  import { tabPath } from '../../nav';
  import { router } from '../../router.svelte';
  import CommandReceipt from '../../shell/CommandReceipt.svelte';
  import { CommandSend } from '../../shell/commandSend.svelte';
  import SlideConfirm from '../../shell/SlideConfirm.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { liveAccountsPath, parseLiveAccountsModel, type LiveAccountsEnvelope } from '../auto/live';
  import { accountPath } from '../auto/paper';
  import { moneyText } from '../auto/view';
  import { orderDraft } from './orderDraft.svelte';
  import WorkingOrders from './WorkingOrders.svelte';
  import LotOrigin from '../../shell/LotOrigin.svelte';
  import { LOT_ORIGIN_WORD } from '../../shell/lotOrigin';
  import { workingOrderOf, type WorkingOrder } from './workingOrders';
  import { orderPreviewPath, parseOrderPreview, rateText, type OrderPreviewEnvelope } from './orderPreview';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import {
    LANE_NOTE,
    PLAYBOOK_CHOICES,
    TIF_WORD,
    VENUE_WORD,
    RESTING_SELL_NOTE,
    addRuleWhy,
    bandWhy,
    entryRuleWhy,
    restingSellNote,
    fieldsOf,
    needsAmountConfirm,
    tifChoices,
    type HumanPlaybook,
    type Market,
  } from './orderTicket';
  import { say } from '../../glossary';

  /** 관리 방식의 이름 — 플레이북은 러너 플레이북 사전 그대로. */
  function playbookName(value: HumanPlaybook): string {
    return value === 'none' ? '플레이북 없음' : say('playbook', value, value);
  }

  let {
    market,
    symbol,
    name,
    instrumentIds,
    quote,
  }: {
    market: Market;
    symbol: string;
    name: string | null;
    instrumentIds: readonly string[];
    /** 실시간 시세(수집기) — 시장가 미리보기의 가격(매수 = 매도 1호가, 매도 = 매수 1호가). */
    quote: { price: string | null; bid: string | null; ask: string | null } | null;
  } = $props();

  /** 계좌 장부(보유 로트 · 미체결 · 장부 현금)를 다시 읽는 박자. */
  const BOOK_MS = 15_000;
  /** 실거래 집행은 30초마다 상태를 다시 쓴다. */
  const LIVE_MS = 30_000;
  const RECEIPTS = 5;

  const shown = $derived(orderDraft.open && orderDraft.market === market && orderDraft.symbol === symbol);
  const title = $derived(name ?? symbol);

  $effect(() => {
    if (!shown) return;
    return commandDesk.demand('order-ticket');
  });

  // ── 실거래 계좌 켜기 상태 ──
  let liveModel = $state.raw<LiveAccountsEnvelope | null>(null);
  function loadLive(): void {
    void requestJson(liveAccountsPath(), { method: 'GET' }, parseLiveAccountsModel).then((got) => {
      if (got.ok) liveModel = got.value;
    });
  }
  $effect(() => {
    if (!shown) return;
    loadLive();
    const timer = setInterval(loadLive, LIVE_MS);
    return () => clearInterval(timer);
  });

  const cmd = $derived(commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : null);
  const accounts = $derived<OrderAccount[]>(cmd?.order_accounts.filter((a) => a.market === market) ?? []);
  const acct = $derived<OrderAccount | null>(accounts.find((a) => a.account_id === orderDraft.account) ?? accounts[0] ?? null);
  const liveRow = $derived(acct?.lane === 'LIVE' ? (liveModel?.data.accounts.find((l) => l.account_id === acct.account_id) ?? null) : null);
  const liveOn = $derived(liveRow?.approval === 'ON');

  $effect(() => {
    // 고른 계좌가 목록에 없으면(처음 · 시장이 바뀜) 첫 계좌(Shadow 가 맨 앞 — 서버 순서).
    if (acct && orderDraft.account !== acct.account_id) orderDraft.account = acct.account_id;
  });

  // ── 고른 계좌의 장부(보유 로트 · 미체결 · 장부 현금) ──
  let book = $state.raw<RuntimeAccountEnvelope | null>(null);
  let bookSeq = 0;
  function loadBook(account: string): void {
    const mine = ++bookSeq;
    void requestJson(accountPath(market, account), { method: 'GET' }, parseRuntimeAccount).then((got) => {
      if (mine === bookSeq && got.ok) book = got.value;
    });
  }
  $effect(() => {
    const id = acct?.account_id;
    if (!shown || !id) return;
    book = null;
    loadBook(id);
    const timer = setInterval(() => loadBook(id), BOOK_MS);
    return () => clearInterval(timer);
  });

  const ids = $derived(new Set(instrumentIds));
  const lots = $derived<LotRow[]>((book?.data.lots ?? []).filter((l) => ids.has(l.instrument_id)));
  const openOrders = $derived((book?.data.open_orders ?? []).filter((o) => typeof o.instrument_id === 'string' && ids.has(o.instrument_id)));
  const working = $derived(openOrders.map(workingOrderOf).filter((o): o is WorkingOrder => o !== null));
  // ── 익절선(TP_LINE, de ad3a37ca5) — 로트의 익절선(러너가 지켜보는 선)을 차트에 그리고, 끈 자리 · 정하기를 익절선 제안으로 ──
  $effect(() => {
    if (!shown) return;
    orderDraft.heldTp = lots.filter((l) => l.tp_line !== null).map((l) => ({ position_id: l.position_id, price: l.tp_line as string, qty: l.qty }));
  });
  const tpLot = $derived<LotRow | null>(orderDraft.tpMove ? (lots.find((l) => l.position_id === orderDraft.tpMove?.position_id) ?? null) : null);
  let tpSend = $state.raw<CommandSend | null>(null);
  onDestroy(() => tpSend?.dispose());
  /** 익절선 명령을 보낼 수 있나 — 앞 명령 · 로트 · 서버 계좌 줄의 TP_LINE 칸(위험 축소: 낡은 revision 도 통과) · 사유. */
  function tpBase(): { ok: boolean; why: string | null } {
    if (tpSend && tpSend.fired && !tpSend.refused && !tpSend.receipt?.settled) return { ok: false, why: '앞 익절선 명령의 결과를 기다리는 중' };
    if (!tpLot) return { ok: false, why: '고른 계좌 장부에 이 로트가 없음 — 계좌를 바꿨거나 로트가 닫힘' };
    if (commandDesk.state.kind === 'off') return { ok: false, why: commandDesk.state.reason };
    if (!cmd || !acct) return { ok: false, why: '명령 표면을 아직 읽지 못함' };
    const row = acct.commands.find((c) => c.kind === 'TP_LINE');
    if (!row) return { ok: false, why: acct.commands_blank_reason ?? '익절선 명령을 지금 내놓지 않음' };
    if (!row.allowed) return { ok: false, why: reasonText(row.blank_reason) };
    if (reason.trim() === '') return { ok: false, why: '사유를 적는다(원장 옆 사유 기록에 남는다)' };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  }
  /** 정하기 · 옮기기 — 0보다 큰 새 선, 지금 선과 다름(러너 TP_UNCHANGED). */
  const tpGate = $derived.by((): { ok: boolean; why: string | null } => {
    const t = orderDraft.tpMove;
    if (!t) return { ok: false, why: null };
    const at = Number(t.price);
    if (!(Number.isFinite(at) && at > 0)) return { ok: false, why: '새 익절선 — 0보다 큰 수' };
    if (tpLot?.tp_line != null && Number(tpLot.tp_line) === at) return { ok: false, why: '지금 익절선과 같음 — 바꿀 것이 없음' };
    return tpBase();
  });
  /** 해제 — 선이 있을 때만(러너 TP_NONE). */
  const tpRetireGate = $derived.by((): { ok: boolean; why: string | null } => (tpLot?.tp_line ? tpBase() : { ok: false, why: '해제할 익절선이 없음' }));
  /** 지금 매수 1호가 이하인 선 — 적용되면 곧바로 닿아 매도가 나간다(막지 않고 말만). */
  const tpNearWhy = $derived.by((): string | null => {
    const t = orderDraft.tpMove;
    const bidText = quote?.bid ?? null;
    if (!t || bidText === null || !(Number(t.price) > 0) || !(Number(bidText) > 0)) return null;
    return Number(t.price) <= Number(bidText) ? `지금 매수 1호가(${bidText}) 이하 — 적용되면 곧바로 닿아 로트 전량 매도가 나간다` : null;
  });

  function fireTp(retire: boolean): void {
    const t = orderDraft.tpMove;
    const g = retire ? tpRetireGate : tpGate;
    if (!g.ok || !t || !tpLot || !acct || !cmd?.csrf_token) return;
    tpSend?.dispose();
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    tpSend = send;
    void send.send(cmd.csrf_token, {
      command_id: send.commandId,
      kind: 'TP_LINE',
      target: { kind: 'POSITION', id: tpLot.position_id },
      expected_revision: tpLot.state_revision,
      reason: reason.trim(),
      account: acct.account_id,
      // tp 를 싣지 않으면 익절선 해제(de ad3a37ca5).
      ...(retire ? {} : { payload: { tp: t.price.trim() } }),
    });
  }
  const lot = $derived<LotRow | null>(lots.find((l) => l.position_id === orderDraft.sellLot) ?? lots[0] ?? null);
  /** 매수가 고른 보유 로트에 더 사는 것(ADD)인가. */
  const adding = $derived(orderDraft.side === 'BUY' && orderDraft.add);
  $effect(() => {
    // 장부를 읽었는데 이 종목 보유 로트가 없으면 추가 매수는 없다 — 새 로트 진입으로.
    if (orderDraft.add && book && lots.length === 0) orderDraft.add = false;
  });

  // ── 손절 올림(STOP_RAISE) — 보유 로트의 러너 손절을 차트에 그리고, 끈 자리를 올림 제안으로 ──
  $effect(() => {
    if (!shown) return;
    orderDraft.held = lots.filter((l) => l.stop !== null).map((l) => ({ position_id: l.position_id, stop: l.stop as string, qty: l.qty }));
  });
  const raiseLot = $derived<LotRow | null>(orderDraft.raise ? (lots.find((l) => l.position_id === orderDraft.raise?.position_id) ?? null) : null);
  let raiseSend = $state.raw<CommandSend | null>(null);
  onDestroy(() => raiseSend?.dispose());
  /** 보낼 수 있나 — 올리기만(지금 손절보다 위) · 서버 계좌 줄의 STOP_RAISE 칸 · 사유. 아니면 그 한 줄. */
  const raiseGate = $derived.by((): { ok: boolean; why: string | null } => {
    const r = orderDraft.raise;
    if (!r) return { ok: false, why: null };
    if (raiseSend && raiseSend.fired && !raiseSend.refused && !raiseSend.receipt?.settled) return { ok: false, why: '앞 손절 올림의 결과를 기다리는 중' };
    if (!raiseLot) return { ok: false, why: '고른 계좌 장부에 이 로트가 없음 — 계좌를 바꿨거나 로트가 닫힘' };
    if (raiseLot.stop === null) return { ok: false, why: reasonText(raiseLot.stop_blank_reason) };
    const at = Number(r.price);
    const now_ = Number(raiseLot.stop);
    if (!(Number.isFinite(at) && at > 0)) return { ok: false, why: '새 손절가 — 0보다 큰 수' };
    if (!(at > now_)) return { ok: false, why: `지금 손절선(${raiseLot.stop}) 이하 — 손절은 올리기만 된다` };
    if (commandDesk.state.kind === 'off') return { ok: false, why: commandDesk.state.reason };
    if (!cmd || !acct) return { ok: false, why: '명령 표면을 아직 읽지 못함' };
    const row = acct.commands.find((c) => c.kind === 'STOP_RAISE');
    if (!row) return { ok: false, why: acct.commands_blank_reason ?? '손절 올림 명령을 지금 내놓지 않음' };
    if (!row.allowed) return { ok: false, why: reasonText(row.blank_reason) };
    if (reason.trim() === '') return { ok: false, why: '사유를 적는다(원장 옆 사유 기록에 남는다)' };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  });

  function fireRaise(): void {
    const r = orderDraft.raise;
    if (!raiseGate.ok || !r || !raiseLot || !acct || !cmd?.csrf_token) return;
    raiseSend?.dispose();
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    raiseSend = send;
    void send.send(cmd.csrf_token, {
      command_id: send.commandId,
      kind: 'STOP_RAISE',
      target: { kind: 'POSITION', id: raiseLot.position_id },
      expected_revision: raiseLot.state_revision,
      reason: reason.trim(),
      account: acct.account_id,
      payload: { stop: r.price },
    });
  }

  // ── 칸 → 서버 칸 ──
  const instrumentId = $derived(instrumentIds.length === 1 ? instrumentIds[0] : null);
  const idWhy = $derived(instrumentIds.length > 1 ? `러너 종목 id 가 둘 이상(${instrumentIds.join(' · ')}) — 어느 것으로 살지 정할 수 없어 신규 매수 대상이 아님` : null);
  const draft = $derived(orderDraft.draft());
  const tifs = $derived(acct ? tifChoices(acct.venue, market, orderDraft.type) : ['DAY' as const]);
  $effect(() => {
    if (!tifs.includes(orderDraft.tif)) orderDraft.tif = 'DAY';
  });
  const amountConfirmNeeded = $derived(acct ? needsAmountConfirm(acct.lane, draft) : false);
  let amountOk = $state(false);
  $effect(() => {
    // 칸이 바뀌면 금액 확인을 다시 받고, 끝난 앞 주문의 밀기 손잡이는 새 주문용으로 돌린다.
    void [orderDraft.qty, orderDraft.limit, orderDraft.type, orderDraft.side, orderDraft.sellAll, acct?.account_id];
    amountOk = false;
    untrack(() => {
      if (pending && (pending.refused || pending.receipt?.settled)) {
        pending = null;
        slideGen += 1;
      }
    });
  });
  const built = $derived(acct ? fieldsOf(draft, acct.venue, instrumentId, amountConfirmNeeded && amountOk) : null);
  // ── 서버 미리보기(호가 단위 · 가격 제한폭 · 수수료 · 증권사 현금) — 칸이 멈춘 뒤 한 번 ──
  const PREVIEW_WAIT_MS = 300;
  let preview = $state.raw<OrderPreviewEnvelope | null>(null);
  let previewSeq = 0;
  const previewPrice = $derived(
    orderDraft.type === 'LIMIT' ? orderDraft.limit.trim() || null : orderDraft.side === 'BUY' ? (quote?.ask ?? null) : (quote?.bid ?? null),
  );
  $effect(() => {
    const account = acct?.account_id;
    const q = {
      market,
      symbol,
      account: account ?? '',
      side: orderDraft.side,
      price: previewPrice,
      qty: orderDraft.qty.trim() || null,
      order_type: orderDraft.type,
      playbook: orderDraft.side === 'BUY' && !orderDraft.add ? orderDraft.playbook : null,
      stop_line: orderDraft.side === 'BUY' && orderDraft.add ? null : orderDraft.stop.trim() || null,
    };
    if (!shown || !account) return;
    const mine = ++previewSeq;
    const timer = setTimeout(() => {
      void requestJson(orderPreviewPath(q), { method: 'GET' }, parseOrderPreview).then((got) => {
        if (mine === previewSeq) preview = got.ok ? got.value : null;
      });
    }, PREVIEW_WAIT_MS);
    return () => clearTimeout(timer);
  });
  const pv = $derived(preview?.data.account_id === acct?.account_id ? (preview?.data ?? null) : null);

  let sends = $state.raw<{ send: CommandSend; label: string; note: string | null }[]>([]);
  onDestroy(() => sends.forEach((s) => s.send.dispose()));
  /** 실거래 밀어서 확정 — 보낸 그 명령의 영수증 phase 를 따른다(끝나면 칸을 고칠 때 새 손잡이). */
  let pending = $state.raw<CommandSend | null>(null);
  /** 밀기 손잡이의 세대 — 보낸 손잡이는 그대로 영수증을 따르고, 끝난 뒤 칸을 고치면 새 손잡이(보낸 순간 다시 만들지 않는다). */
  let slideGen = $state(0);
  let reason = $state('');

  /** 보낼 수 있나 — 서버 계좌 줄의 그 명령 칸 · 대상 · revision · 칸 · 사유 · 실거래 켜짐 · 금액 확인. 아니면 그 한 줄. */
  const gate = $derived.by((): { ok: boolean; why: string | null } => {
    const last = sends[0]?.send;
    if (last && last.fired && !last.refused && !last.receipt?.settled && last.unknown !== 'unavailable' && last.unknown !== 'absent') {
      return { ok: false, why: '앞 주문의 결과를 기다리는 중 — 영수증이 끝나면 다음 주문' };
    }
    if (commandDesk.state.kind === 'off') return { ok: false, why: commandDesk.state.reason };
    if (!cmd) return { ok: false, why: '명령 표면을 아직 읽지 못함' };
    if (!acct) return { ok: false, why: cmd.order_accounts_blank_reason ?? `${market === 'KR' ? '국장' : '미장'} 주문 계좌가 없음` };
    if (!built) return { ok: false, why: null };
    if (!built.ok) return { ok: false, why: orderDraft.side === 'BUY' && !adding && idWhy ? idWhy : built.why };
    const row = acct.commands.find((c) => c.kind === built.kind);
    if (!row) return { ok: false, why: acct.commands_blank_reason ?? '이 주문 명령을 지금 내놓지 않음' };
    if (!row.allowed) return { ok: false, why: reasonText(row.blank_reason) };
    if (acct.lane === 'LIVE' && !liveOn) return { ok: false, why: '실거래 꺼짐 — 자동매매 페이지에서 이 계좌를 켜야 보낸다' };
    if ((orderDraft.side === 'SELL' || adding) && !lot) return { ok: false, why: '이 계좌에 이 종목의 보유 로트가 없음' };
    if (orderDraft.side === 'BUY' && !adding && acct.revision === null) return { ok: false, why: `현재 revision 값 없음 — ${reasonText(acct.revision_blank_reason)}` };
    const addWhy = addRuleWhy(draft, lot);
    if (addWhy) return { ok: false, why: addWhy };
    // 같은 종목 두 번째 진입도 보유 로트의 무효화선 위에서만(리드 10-15).
    const entryWhy = entryRuleWhy(draft, lots);
    if (entryWhy) return { ok: false, why: entryWhy };
    const outside = bandWhy(orderDraft.type, orderDraft.limit, pv?.band ?? null);
    if (outside) return { ok: false, why: outside };
    if (amountConfirmNeeded && !amountOk) return { ok: false, why: '금액을 한 번 더 확인한다' };
    if (reason.trim() === '') return { ok: false, why: '사유를 적는다(원장 옆 사유 기록에 남는다)' };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  });


  function fire(): void {
    if (!gate.ok || !acct || !built?.ok || !cmd?.csrf_token) return;
    const token = cmd.csrf_token;
    const sell = orderDraft.side === 'SELL';
    // 매도 · 추가 매수는 보유 로트가 대상(그 로트의 revision), 신규 매수는 계좌(SYSTEM, 계좌 제어 revision).
    const onLot = sell || adding ? lot : null;
    const target = onLot ? { kind: 'POSITION', id: onLot.position_id } : acct.target;
    const revision = onLot ? onLot.state_revision : acct.revision;
    if (revision === null) return;
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    const verb = sell ? (built.kind === 'EXIT' ? '청산' : '줄이기') : adding ? '추가 매수' : '매수';
    const note = restingSellNote(acct.lane, orderDraft) ? RESTING_SELL_NOTE : null;
    sends = [{ send, label: `${verb} · ${acct.account_id}`, note }, ...sends].slice(0, RECEIPTS);
    pending = send;
    void send.send(token, {
      command_id: send.commandId,
      kind: built.kind,
      target,
      expected_revision: revision,
      reason: reason.trim(),
      ...(onLot ? { account: acct.account_id } : {}),
      payload: built.fields,
    });
  }

  function liveWord(a: OrderAccount): string {
    if (a.lane !== 'LIVE') return '';
    const row = liveModel?.data.accounts.find((l) => l.account_id === a.account_id);
    return row?.approval === 'ON' ? ' · 켜짐' : row?.approval === 'OFF' ? ' · 꺼짐' : ' · 상태 대기';
  }

  // ── 창 옮기기(머리를 잡고) ──
  let box = $state<HTMLElement | null>(null);
  let grab: { dx: number; dy: number } | null = null;
  function down(e: PointerEvent): void {
    if (!box || (e.target as HTMLElement).closest('button')) return;
    const r = box.getBoundingClientRect();
    grab = { dx: e.clientX - r.left, dy: e.clientY - r.top };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }
  function move(e: PointerEvent): void {
    if (!grab || !box) return;
    const w = box.offsetWidth;
    const x = Math.max(0, Math.min(window.innerWidth - w, e.clientX - grab.dx));
    const y = Math.max(0, Math.min(window.innerHeight - 48, e.clientY - grab.dy));
    orderDraft.place(Math.round(x), Math.round(y));
  }
  function up(): void {
    grab = null;
  }
  // 기억한 자리(D6 B) — 그 뒤 창을 줄였으면 머리가 화면 밖에 남지 않게 안으로 당긴다(저장값은 그대로, 다음 끌기에 바뀐다).
  const where = $derived.by(() => {
    const p = orderDraft.pos;
    if (!p) return 'left:24px;bottom:24px';
    const x = Math.max(0, Math.min(p.x, window.innerWidth - 160));
    const y = Math.max(0, Math.min(p.y, window.innerHeight - 48));
    return `left:${x}px;top:${y}px`;
  });
  const verb = $derived(orderDraft.side === 'BUY' ? (adding ? '추가 매수' : '매수') : orderDraft.sellAll ? '청산' : '매도');
</script>

{#if shown}
  {#if orderDraft.folded}
    <button type="button" class="pill" style={where} onclick={() => (orderDraft.folded = false)}>
      주문 · {title}{#if openOrders.length} · 미체결 {openOrders.length}{/if} ▴
    </button>
  {:else}
    <section class="ticket" class:live={acct?.lane === 'LIVE'} style={where} bind:this={box} aria-label="주문 창 — {title}">
      <header role="group" aria-label="주문 창 머리 — 끌어서 옮김" onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up}>
        <span>주문 · <strong>{title}</strong></span>
        <span class="sp"></span>
        <button type="button" class="tb" aria-label="접기" onclick={() => (orderDraft.folded = true)}>접기</button>
        <button type="button" class="tb" aria-label="닫기" onclick={() => orderDraft.close()}>닫기</button>
      </header>
      <div class="body">
        <label class="fld">
          계좌
          <select bind:value={orderDraft.account} disabled={accounts.length === 0}>
            {#each accounts as a (a.account_id)}<option value={a.account_id}>{a.account_id} · {VENUE_WORD[a.venue]}{liveWord(a)}</option>{/each}
          </select>
        </label>
        {#if acct}
          <p class="note" class:warn={acct.lane === 'LIVE'}>
            {#if acct.lane === 'LIVE' && !liveOn}실거래 꺼짐 — <a href={router.href(tabPath('auto', market === 'KR' ? 'kr' : 'us'))}>자동매매에서 켜기 →</a>{:else}{LANE_NOTE[acct.lane]}{/if}
          </p>
        {:else}
          <p class="note">{cmd ? reasonText(cmd.order_accounts_blank_reason) : '명령 표면을 읽는 중'}</p>
        {/if}

        {#if orderDraft.raise}
          {@const r = orderDraft.raise}
          <div class="raise" aria-label="손절 올림">
            <p class="pr"><span>손절 올림</span><b>{raiseLot ? `${raiseLot.qty}주 · 지금 ${raiseLot.stop ?? '—'} → ${r.price}` : `→ ${r.price}`}</b></p>
            <p class="sub">위험 축소 명령(올리기만) — 러너가 적용을 확인하면 차트의 보유 손절선이 그 자리로 옮겨진다. 그 전에는 원래 선 그대로</p>
            <label class="fld">사유<input bind:value={reason} maxlength={cmd?.limits.reason_max_chars ?? 500} placeholder="왜 손절을 올리는가" /></label>
            <div class="row2">
              <button type="button" class="submit" aria-disabled={!raiseGate.ok} onclick={fireRaise}>손절 올림 보내기</button>
              <button type="button" class="tb" onclick={() => (orderDraft.raise = null)}>제안 지우기</button>
            </div>
            {#if raiseGate.why}<p class="why">{raiseGate.why}</p>{:else if raiseGate.ok}{@const note = acct?.commands.find((c) => c.kind === 'STOP_RAISE')?.notice}{#if note}<p class="sub">{note}</p>{/if}{/if}
            {#if raiseSend}
              {#if raiseSend.refused}<p class="why">보내지 않음 — {raiseSend.refused.message}</p>{/if}
              {#if raiseSend.unknown}<p class="why">결과 미확정 — 영수증 확인 {raiseSend.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
              {#if raiseSend.receipt}<CommandReceipt receipt={raiseSend.receipt} />{/if}
            {/if}
          </div>
        {/if}

        {#if orderDraft.tpMove}
          {@const t = orderDraft.tpMove}
          <div class="raise" aria-label="익절선">
            <p class="pr"><span>익절선</span><b>{tpLot ? `${tpLot.qty}주 · 지금 ${tpLot.tp_line ?? tpLot.tp_line_blank_reason ?? '정한 익절선 없음'} → ${t.price || '?'}` : `→ ${t.price || '?'}`}</b></p>
            <label class="fld"
              >새 익절선<input
                class="num"
                inputmode="decimal"
                value={t.price}
                oninput={(e) => (orderDraft.tpMove = { position_id: t.position_id, price: e.currentTarget.value })}
              /></label
            >
            <p class="sub">증권사에 걸어 두지 않고 러너가 지켜본다 — 매수 1호가가 이 선에 닿으면 로트 전량을 이 가격에 지정가 매도로 내고, 다시 내려가면 그 주문을 거두고 계속 본다(백업 손절을 줄이지 않음). 러너가 적용하면 차트의 익절선이 옮겨진다</p>
            {#if tpNearWhy}<p class="sub warn">{tpNearWhy}</p>{/if}
            <label class="fld">사유<input bind:value={reason} maxlength={cmd?.limits.reason_max_chars ?? 500} placeholder="왜 익절선을 정하거나 옮기는가" /></label>
            <div class="row2">
              <button type="button" class="submit" aria-disabled={!tpGate.ok} onclick={() => fireTp(false)}>{tpLot?.tp_line ? '익절선 옮기기' : '익절선 정하기'}</button>
              <button type="button" class="tb" onclick={() => (orderDraft.tpMove = null)}>제안 지우기</button>
            </div>
            {#if tpGate.why}<p class="why">{tpGate.why}</p>{/if}
            {#if tpLot?.tp_line}
              <button type="button" class="tb" aria-disabled={!tpRetireGate.ok} onclick={() => fireTp(true)}>익절선 해제 — 러너가 더는 보지 않음</button>
            {/if}
            {#if tpSend}
              {#if tpSend.refused}<p class="why">보내지 않음 — {tpSend.refused.message}</p>{/if}
              {#if tpSend.unknown}<p class="why">결과 미확정 — 영수증 확인 {tpSend.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
              {#if tpSend.receipt}<CommandReceipt receipt={tpSend.receipt} />{/if}
            {/if}
          </div>
        {/if}

        <div class="segs">
          <div class="seg2" role="group" aria-label="매수 · 매도">
            <button type="button" class="buy" aria-pressed={orderDraft.side === 'BUY'} onclick={() => (orderDraft.side = 'BUY')}>매수</button>
            <button type="button" class="sell" aria-pressed={orderDraft.side === 'SELL'} onclick={() => (orderDraft.side = 'SELL')}>매도</button>
          </div>
          <div class="seg2" role="group" aria-label="주문 방식">
            <button type="button" aria-pressed={orderDraft.type === 'LIMIT'} onclick={() => (orderDraft.type = 'LIMIT')}>지정가</button>
            <button type="button" aria-pressed={orderDraft.type === 'MARKET'} onclick={() => (orderDraft.type = 'MARKET')}>시장가</button>
          </div>
        </div>

        {#if orderDraft.side === 'BUY' && lots.length}
          <div class="seg2" role="group" aria-label="새 로트 · 추가 매수">
            <button type="button" aria-pressed={!orderDraft.add} onclick={() => (orderDraft.add = false)}>새 로트 진입</button>
            <button type="button" aria-pressed={orderDraft.add} onclick={() => (orderDraft.add = true)}>보유 로트에 추가</button>
          </div>
        {/if}

        {#if orderDraft.side === 'SELL' || adding}
          {#if lots.length}
            <label class="fld">
              보유 로트
              <select bind:value={orderDraft.sellLot}>
                {#each lots as l (l.position_id)}<option value={l.position_id}>{l.origin && LOT_ORIGIN_WORD[l.origin] ? `${LOT_ORIGIN_WORD[l.origin]} · ` : ''}{l.qty}주 · 평단 {l.avg_price}{l.stop ? ` · 손절 ${l.stop}` : ''}{l.tp_line ? ` · 익절 ${l.tp_line}` : ''}</option>{/each}
              </select>
            </label>
            {#if lot}
              {@const cur = lot}
              <p class="sub">
                고른 로트 — <LotOrigin origin={cur.origin} why={cur.origin_blank_reason} /> · 익절선 {cur.tp_line ?? cur.tp_line_blank_reason ?? '정한 익절선 없음'}
                <button type="button" class="tb" onclick={() => (orderDraft.tpMove = { position_id: cur.position_id, price: cur.tp_line ?? '' })}>{cur.tp_line ? '익절선 옮기기 · 해제' : '익절선 정하기'}</button>
              </p>
            {/if}
            {#if orderDraft.side === 'SELL'}<label class="check"><input type="checkbox" bind:checked={orderDraft.sellAll} /> 전량(청산)</label>{/if}
          {:else}
            <p class="note">{book ? '이 계좌에 이 종목의 보유 로트가 없음' : '계좌 장부를 읽는 중'}</p>
          {/if}
        {/if}

        <div class="row2">
          {#if !(orderDraft.side === 'SELL' && orderDraft.sellAll)}
            <label class="fld">수량(주)<input class="num" inputmode="numeric" bind:value={orderDraft.qty} /></label>
          {/if}
          <label class="fld">지정가<input class="num" inputmode="decimal" bind:value={orderDraft.limit} disabled={orderDraft.type !== 'LIMIT'} placeholder={orderDraft.type === 'LIMIT' ? '' : '시장가'} /></label>
        </div>
        {#if adding}
          <p class="sub">추가 매수 — 평단 아래도 되지만 그 로트의 손절(무효화선) 위에서만(러너 규칙). 손절 · 익절 · 관리 방식은 그 로트의 것 그대로이고, 사람의 추가 매수는 그 로트의 위험 예산을 늘린다</p>
        {:else if orderDraft.side === 'BUY'}
          <div class="row2">
            <label class="fld">손절선<em>필수</em><input class="num" inputmode="decimal" bind:value={orderDraft.stop} /></label>
            <label class="fld">익절선<input class="num" inputmode="decimal" bind:value={orderDraft.tp} placeholder="없음" /></label>
          </div>
          <fieldset class="pb">
            <legend>관리 방식</legend>
            {#each PLAYBOOK_CHOICES as choice (choice.value)}
              <label class="pbo">
                <input type="radio" name="order-playbook" value={choice.value} bind:group={orderDraft.playbook} />
                <span><b>{playbookName(choice.value)}</b><small>{choice.line}</small></span>
              </label>
            {/each}
          </fieldset>
        {/if}
        <label class="fld">
          체결 조건
          <select bind:value={orderDraft.tif}>
            {#each tifs as t (t)}<option value={t}>{TIF_WORD[t]}</option>{/each}
          </select>
        </label>

        <div class="prev" aria-label="미리보기">
          {#if pv && orderDraft.side === 'BUY' && orderDraft.type === 'MARKET'}
            {@const mc = pv.market_ceiling}
            <!-- §9-3 H2 ②: 시장가 매수는 최대 체결가가 있는 지정가로 나간다 — 서버가 러너와 같은 함수로 낸 추정. -->
            <p class="pr"><span>주문 방식</span><b>{mc ? `시장가 (최대 체결가 ≈ ${mc.ceiling}, +${mc.cap_pct}%${mc.at_upper ? ' · 상한가에서 멈춤' : ''})` : `시장가 — ${reasonText(pv.market_ceiling_blank_reason)}`}</b></p>
            {#if mc}<p class="sub">매도 1호가 {mc.basis.ask}{#if mc.basis.observed_at} · {kstStamp(mc.basis.observed_at, now.ms)}{/if} 기준 추정 — 러너가 주문을 낼 때 그때의 매도 1호가로 다시 정하고, 넘는 수량은 그 가격에 걸려 남는다(취소 · 정정 가능)</p>{/if}
          {/if}
          {#if pv && orderDraft.side === 'BUY' && !adding && orderDraft.playbook !== 'none'}
            {@const pz = pv.playbook_zone}
            <!-- §9-3 X3: 플레이북 진입의 무효선 X — 러너가 게시한 합류 띠로 러너와 같은 함수가 낸 추정. -->
            <p class="pr" class:warn={pz?.below_entry === false}>
              <span>무효선 X</span>
              <b>{pz ? `≈ ${pz.x}${pz.below_entry === false ? ' — 진입가 이상이라 러너가 거부함' : ''}` : reasonText(pv.playbook_zone_blank_reason)}</b>
            </p>
            {#if pz}<p class="sub">존 {pz.zone.lo}–{pz.zone.hi} · {pz.zone.holds_price ? '가격을 품은 띠' : '가격 아래 지지 띠'}{#if pz.observed_at} · {kstStamp(pz.observed_at, now.ms)} 관측{/if}{#if pz.entry} · 진입가 {pz.entry.price}{pz.entry.kind === 'MARKET_CEILING' ? '(최대 체결가 추정)' : ''}{/if} 기준 추정 — 러너가 판단 회차에 자기 보기로 다시 정한다</p>{/if}
          {/if}
          {#if pv}
            <p class="pr"><span>호가 단위</span><b>{pv.tick ? `${pv.tick.size}${pv.tick.aligned ? '' : ` · 단위 밖(${pv.tick.down} / ${pv.tick.up})`}` : reasonText(pv.tick_blank_reason)}</b></p>
            <p class="pr"><span>가격 제한폭</span><b>{pv.band ? `${pv.band.lower} ~ ${pv.band.upper}` : reasonText(pv.band_blank_reason)}</b></p>
            {#if pv.band}<p class="sub">기준가 {pv.band.reference}({pv.band.reference_date} 종가{pv.band.ex_day_actions ? ` · 오늘 기업행동 ${pv.band.ex_day_actions}건 반영` : ''})</p>{/if}
            <p class="pr"><span>수수료 · 세금(한 번 체결)</span><b>{pv.fee ? moneyText(pv.fee.amount, pv.fee.currency) : reasonText(pv.fee_blank_reason)}</b></p>
            {#if pv.lane !== 'SHADOW'}<p class="pr"><span>증권사 주문가능</span><b>{pv.broker_cash?.orderable_cash ? moneyText(pv.broker_cash.orderable_cash, pv.broker_cash.currency) : reasonText(pv.broker_cash_blank_reason)}</b></p>{/if}
            {#if pv.lane === 'LIVE'}
              {@const bl = pv.broker_limits}
              {#if bl}
                {#if orderDraft.side === 'SELL'}<p class="pr"><span>증권사 판매가능</span><b>{bl.sellable_quantity !== null ? `${bl.sellable_quantity}주` : reasonText(bl.sellable_quantity_blank_reason)}</b></p>{/if}
                <p class="pr"><span>증권사 상하한가</span><b>{bl.price_limit ? `${bl.price_limit.lower ?? '—'} ~ ${bl.price_limit.upper ?? '—'}` : reasonText(bl.price_limit_blank_reason)}</b></p>
                <p class="pr"><span>증권사 수수료율</span><b>{bl.commission_rate !== null ? rateText(bl.commission_rate) : reasonText(bl.commission_rate_blank_reason)}</b></p>
                <p class="sub" class:warn={bl.stale}>{bl.basis}{bl.observed_at ? ` · ${kstStamp(bl.observed_at, now.ms)} 읽음` : ''}{bl.stale ? ' · 15분 넘게 지난 값' : ''}</p>
              {:else}
                <p class="pr"><span>증권사 한도</span><b>{reasonText(pv.broker_limits_blank_reason)}</b></p>
              {/if}
            {/if}
          {:else}
            <p class="sub">{acct ? '미리보기를 받는 중' : '계좌가 없어 미리보기 없음'}</p>
          {/if}
          {#if book?.data.account}
            <p class="pr"><span>장부 현금 · 예약</span><b>{moneyText(book.data.account.cash, book.data.account.currency)} · {moneyText(book.data.account.reserved, book.data.account.currency)}</b></p>
            {#if pv}<p class="sub">{pv.buying_power_rule}</p>{/if}
          {/if}
          {#if orderDraft.side === 'SELL' && lot}<p class="pr"><span>매도가능(이 로트)</span><b>{lot.qty}주</b></p>{/if}
          {#each pv?.gaps ?? [] as g (g.field)}<ContractGap field="증권사 한도" reason={g.reason} compact />{/each}
        </div>

        <label class="fld">사유<input bind:value={reason} maxlength={cmd?.limits.reason_max_chars ?? 500} placeholder="왜 이 주문을 내는가" /></label>
        {#if amountConfirmNeeded}
          <label class="check warn"><input type="checkbox" bind:checked={amountOk} /> 금액 확인 — {orderDraft.type === 'LIMIT' && market === 'KR' && orderDraft.qty && orderDraft.limit ? `${orderDraft.qty}주 × ${orderDraft.limit}원 (1억 원 이상)` : '시장가 · 미장 주문은 금액을 화면이 정하지 못해 한 번 더 확인'}</label>
        {/if}

        {#if restingSellNote(acct?.lane ?? null, orderDraft)}
          <!-- 안전 감사 5(리드 10-15): 확정 전에 — 영수증에도 같은 문장. -->
          <p class="sub warn">{RESTING_SELL_NOTE}</p>
        {/if}
        {#if acct?.lane === 'LIVE' && liveOn}
          {#key slideGen}
            <SlideConfirm label={`실거래 ${verb} · ${acct.account_id}`} enabled={gate.ok || !!pending?.fired} server={pending?.server ?? null} onfire={fire} />
          {/key}
        {:else}
          <button type="button" class="submit" class:buy={orderDraft.side === 'BUY'} class:sell={orderDraft.side === 'SELL'} aria-disabled={!gate.ok} onclick={fire}>
            {verb} · {acct ? VENUE_WORD[acct.venue] : '계좌 없음'}
          </button>
        {/if}
        {#if gate.why}<p class="why">{gate.why}</p>{/if}

        {#each sends as s (s.send.commandId)}
          <div class="rcpt">
            <p class="dim">{s.label}</p>
            {#if s.send.refused}<p class="why">보내지 않음 — {s.send.refused.message}</p>{/if}
            {#if s.send.unknown}<p class="why">결과 미확정 — 영수증 확인 {s.send.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
            {#if s.send.receipt}<CommandReceipt receipt={s.send.receipt} note={s.note} />{/if}
          </div>
        {/each}

        <WorkingOrders orders={working} {acct} {liveOn} {market} band={pv?.band ?? null} loaded={book !== null} />
      </div>
    </section>
  {/if}
{/if}

<style>
  .ticket,
  .pill {
    position: fixed;
    z-index: var(--z-popover, 40);
  }

  .ticket {
    width: 320px;
    max-width: calc(100vw - 32px);
    max-height: calc(100vh - 48px);
    overflow: auto;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: 8px;
    box-shadow: 0 8px 28px rgb(0 0 0 / 0.18);
    font-size: var(--fs-12);
  }

  /* 실거래 = 주의색 선 하나(상자 아님 — 명세 D7). */
  .ticket.live header {
    box-shadow: inset 0 2px 0 var(--warn);
  }

  header {
    display: flex;
    align-items: baseline;
    gap: var(--sp-8);
    padding: 7px 10px;
    border-bottom: 1px solid var(--line);
    cursor: move;
    touch-action: none;
  }

  .sp {
    flex: 1;
  }

  .tb {
    font: inherit;
    font-size: var(--fs-12);
    border: 0;
    background: transparent;
    color: var(--ink2);
    cursor: pointer;
    padding: 0 2px;
  }

  .pill {
    font: inherit;
    font-size: var(--fs-12);
    border: 1px solid var(--line2);
    background: var(--s1);
    color: var(--ink);
    border-radius: 999px;
    padding: 4px 14px;
    cursor: pointer;
  }

  .body {
    display: grid;
    gap: 7px;
    padding: 9px 10px 10px;
  }

  .fld {
    display: grid;
    gap: 2px;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .fld em {
    font-style: normal;
    color: var(--warn);
    margin-left: 4px;
  }

  .fld input,
  .fld select {
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--bg);
    border: 1px solid var(--line2);
    border-radius: 4px;
    padding: 4px 6px;
    min-width: 0;
  }

  .num {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }

  .note {
    margin: -3px 0 0;
    color: var(--ink2);
  }

  .warn {
    color: var(--warn);
  }

  .segs,
  .row2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .pb {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    border: 0;
    min-width: 0;
  }

  .pb legend {
    padding: 0 0 2px;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .pbo {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px;
    align-items: start;
    cursor: pointer;
  }

  .pbo input {
    margin: 3px 0 0;
  }

  .pbo span {
    display: grid;
    gap: 1px;
    min-width: 0;
  }

  .pbo b {
    font-weight: 600;
    color: var(--ink);
    font-size: var(--fs-13);
  }

  .pbo small {
    color: var(--ink3);
    font-size: var(--fs-12);
    line-height: 1.35;
  }

  .seg2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    background: var(--s2);
    border-radius: 6px;
    padding: 2px;
  }

  .seg2 button {
    font: inherit;
    border: 0;
    background: transparent;
    color: var(--ink2);
    padding: 4px 0;
    border-radius: 4px;
    cursor: pointer;
  }

  .seg2 button[aria-pressed='true'] {
    background: var(--s1);
    color: var(--ink);
    font-weight: 600;
    box-shadow: 0 0 0 1px var(--line);
  }

  .seg2 button.buy[aria-pressed='true'] {
    color: var(--up);
  }

  .seg2 button.sell[aria-pressed='true'] {
    color: var(--down);
  }

  .check {
    display: flex;
    gap: 6px;
    align-items: baseline;
    color: var(--ink2);
  }

  .prev {
    border-top: 1px solid var(--line);
    padding-top: 6px;
    display: grid;
    gap: 2px;
  }

  .pr {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin: 0;
  }

  .pr span {
    color: var(--ink3);
  }

  .sub {
    margin: 0;
    color: var(--ink3);
  }

  .pr b {
    font-weight: 500;
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }

  .submit {
    width: 100%;
    font: inherit;
    font-size: var(--fs-13);
    font-weight: 600;
    border: 0;
    border-radius: 6px;
    padding: 8px 0;
    color: var(--s1);
    cursor: pointer;
  }

  .submit.buy {
    background: var(--up);
  }

  .submit.sell {
    background: var(--down);
  }

  .submit[aria-disabled='true'] {
    background: var(--s3, var(--s2));
    color: var(--ink3);
    cursor: not-allowed;
  }

  .why,
  .dim {
    margin: 0;
    color: var(--ink3);
  }

  .raise {
    display: grid;
    gap: 6px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  .rcpt {
    border-top: 1px solid var(--line);
    padding-top: 5px;
  }

  @media (prefers-reduced-motion: no-preference) {
    .ticket {
      animation: rise 180ms var(--ease, ease-out);
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }
</style>
