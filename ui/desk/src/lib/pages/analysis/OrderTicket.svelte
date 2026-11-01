<script lang="ts">
  /**
   * 주문 창(STAGE-BOUNDARIES §9-6 · P-15 · DESK-1018 §3.1, 정민님 D6 B · D7 가 · D8 가) — 종목분석 위에 떠 있는 주문 상자(정민님
   * 10-19 변경 5: 주문을 여는 곳은 이 상자 하나 — 머리 · 차트 도구줄 · 오른쪽 열에 주문 단추 없음). 접힘 = 화면 오른쪽 아래에 붙은 작은
   * 상자(손잡이 ⋮⋮ · 주문 · 종목 · 고른 계좌의 보유 수량 · 펼침 표시 — 정민님 10-19: 호가는 접힌 상자에 없음, 호가 칸 · 펼친 창의 가격 자에), 누르면 그 자리에서 주문 창으로 펼쳐지고 접으면
   * 다시 상자로. PC 는 손잡이를 끌어 어디로든 옮기고(화면 안으로 묶음) 자리와 펼침을 이 브라우저에 기억한다. 폰(≤ 760px)은 접힘 =
   * 탭 바 위 작은 상자, 펼침 = 아래 시트(85vh, 손잡이를 위로 끌면 전체 · 아래로 끌면 접힘).
   *
   * - 지정가만(T2.6, 정민님 2026-10-18 결정 8): 시장가 단추 · 최대 체결가(`market_ceiling`) 칸은 없다. 기본 가격 = 바로 체결되는 쪽의
   *   실시간 최우선 호가(매수 = 매도 1호가, 매도 = 매수 1호가 — 사람이 고치기 전까지 한 번 채움), [−틱][+틱] · ↑↓(칸에 초점이 있을 때)
   *   은 서버 호가 단위 표(`tick`)로만 옮긴다. 매수는 서버 추격 상한(`chase_limit` — 예전 시장가 매수의 최대 체결가)을 지정가로 고를 수 있다.
   * - 수량 = 주 · 금액 · 가용 % 셋이 같은 미리보기로 이어진다. 숫자를 직접 치면 그 칸이 기준(% 는 풀림, 키움 4989), 슬라이더 · 눈금은
   *   `qty_basis=CASH_PCT` 로 묻고 주 수 · 금액 · 수수료는 서버 답(`sizing`)을 그린다 — 화면은 수량 · 수수료를 계산하지 않는다. 금액 ·
   *   % 주문은 기준과 그 값만 보내고 주 수는 서버 주문 문이 받는 순간 정한다(영수증 `sized`).
   * - 지정가가 최우선 호가에서 서버 문턱([U] 3 % 또는 10틱)보다 멀면 서버가 `deviation.needs_confirm` 으로 말하고, 창은 확인 하나를 더
   *   받는다(IBKR Precautionary). 문턱은 서버 상수 — 화면은 다시 견주지 않는다. 미리보기를 못 받으면 같은 확인을 받는다.
   * - 계좌 = 명령 표면의 주문 계좌(모의계좌 KIS · 실계좌 토스, 이 시장 것) — 기본 = 그 시장의 모의계좌(정민님 2026-10-21). 실계좌는 켜기
   *   상태를 실거래 집행이 적은 그대로 보이고, 꺼져 있으면 확정이 잠긴다(켜기는 자동매매 스위치). 자동매매가 OFF(일시정지)여도 사람
   *   주문은 나간다 — 막는 것은 서버 판정(킬 · 실거래 꺼짐 · 러너 미가동 · 판독 불가)뿐.
   * - 매수 = 신규 진입(손절선 필수 — 러너 시나리오의 손절 자리로 미리 채움), 매도 = 보유 로트의 줄이기 · 청산.
   * - 지정가 · 손절 · 익절은 차트의 선과 함께 움직인다(D8 가 — 선을 끌면 칸이, 칸을 고치면 선이). 호가판의 가격을 누르면 지정가로.
   * - 확정: 모의 = 버튼 한 번, 실거래 = 밀어서 확정 + 1억 원 이상(또는 금액을 화면이 모르는 주문)은 금액 한 번 더(D7 가).
   * - 서버 거부 코드는 사유 레지스트리 말(용어집 `orderRefusal`)과 서버 문장으로 보인다.
   * - 미리보기는 칸이 멈춘 뒤(250ms) 묻고, 한 번에 하나만 보낸다(응답 전 바뀐 칸은 마지막 것만 이어서) — UI.md §11 · DESK-1018 §2.2.
   * - 매도 자리(`ui.sell_slot.v1`, T2.5): 걸린 매도 하나의 상태 · 그 주문 · 지켜보는 익절선과 그 사유 · 수량별 손절선 · 서버가 견준 매수
   *   1호가(추정)를 서버 값 그대로. 매도 주문에는 서버 규칙 문장(`rule`)을 그대로 붙인다(화면이 규칙을 만들지 않는다).
   * - 5be401b54: 지정가 기본값 = 서버 `default_price`(원천 · 나이와 함께), ± 틱 = 서버 `tick.prev` · `tick.next`, 호가 거리 확인 =
   *   서버 `sizing.deviation_confirm_required`(주문 문 자신의 규칙 — 창은 다시 견주지 않음, 체크하면 `confirm_deviation: true`), 손절까지
   *   손실 · NAV · R = 서버 `risk`(모든 수량 기준, 수수료 포함, NAV 가 오래면 stale 과 그 까닭). 추가 매수는 `position_id`(그 로트의 손절)로
   *   묻고 stop_line · playbook 은 싣지 않는다. 계약 공백 목록에만: 추가 매수의 위험 예산 · 매도 자리의 백업 손절 · 전환 기록.
   * - 손절 올림(§9-3 STOP_RAISE, U8) · 익절선(TP_LINE) · 추가 매수(ADD) · 미체결 취소 · 정정(WorkingOrders.svelte)은 그대로.
   */
  import { onDestroy, untrack } from 'svelte';
  import { reasonText } from '../../blank';
  import { commandDesk } from '../../data/commands.svelte';
  import { defaultOrderAccount, newCommandId, type OrderAccount, type ReceiptSized } from '../../data/commands';
  import { requestJson, type RequestError } from '../../data/http';
  import { parseRuntimeAccount, type LotRow, type RuntimeAccountEnvelope } from '../../data/runtime';
  import CommandReceipt from '../../shell/CommandReceipt.svelte';
  import { CommandSend } from '../../shell/commandSend.svelte';
  import SlideConfirm from '../../shell/SlideConfirm.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { liveAccountsPath, parseLiveAccountsModel, type LiveAccountsEnvelope } from '../auto/live';
  import { accountPath } from '../auto/paper';
  import { decimalText, moneyText } from '../auto/view';
  import { orderDraft } from './orderDraft.svelte';
  import WorkingOrders from './WorkingOrders.svelte';
  import LineRow from './LineRow.svelte';
  import PriceRuler from './PriceRuler.svelte';
  import type { Mark } from './priceRuler';
  import { MAX_LEGS, MAX_STOPS, MAX_TPS, addLine, applyRatio, atFloor, batchReason, entryStopWarn, invalWarn, pctQty, priceOf, qtyOf, raiseOnly, removeLine, scaleTotal, sellChanges, stopWarn, totalQty, tpWarn, type Change } from './lineOrder';
  import { lineBuyFieldsOf, lotLinesFieldsOf, needsAmountConfirmLines, simpleBuy } from './orderTicket';
  import { workingOrderOf, type WorkingOrder } from './workingOrders';
  import {
    STEP_MARKS_BP,
    bpText,
    deviationText,
    rText,
    tickMove,
    orderPreviewPath,
    parseOrderPreview,
    rateText,
    trimDecimal,
    type OrderPreviewEnvelope,
    type OrderPreviewQuery,
    type SizingStep,
  } from './orderPreview';
  import { parseSellSlots, sellSlotPath, type SellSlotEnvelope } from '../../data/sellSlot';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import {
    PLAYBOOK_CHOICES,
    TIF_WORD,
    VENUE_WORD,
    RESTING_SELL_NOTE,
    amountOk as amountFormatOk,
    rBpOf,
    restingSellNote,
    fieldsOf,
    needsAmountConfirm,
    priceOk,
    tifChoices,
    type Market,
  } from './orderTicket';
  import { say, term } from '../../glossary';

  let {
    market,
    symbol,
    name,
    prefill,
    instrumentIds,
    quote,
    change = null,
  }: {
    market: Market;
    symbol: string;
    name: string | null;
    /** 펼칠 때 미리 채울 값 — 손절 = 러너 시나리오 · 보유의 손절 자리(서버 레벨), 가격 = 실시간 현재가(없으면 마지막 일봉 종가). */
    prefill: { stop: string | null; price: string | null };
    instrumentIds: readonly string[];
    /** 실시간 시세(수집기) — 지정가 기본값(매수 = 매도 1호가, 매도 = 매수 1호가)과 머리의 최우선 호가. */
    quote: { price: string | null; bid: string | null; ask: string | null } | null;
    /** 등락률 %(수집기 실시간 — 전일 종가 대비) — 머리 줄. */
    change?: number | null;
  } = $props();

  /** 계좌 장부(보유 로트 · 미체결 · 장부 현금)를 다시 읽는 박자. */
  const BOOK_MS = 15_000;
  /** 접힌 상자(보유 수량만)의 장부 박자. */
  const BOOK_IDLE_MS = 60_000;
  /** 실거래 집행은 30초마다 상태를 다시 쓴다. */
  const LIVE_MS = 30_000;
  const RECEIPTS = 5;
  /** 칸이 멈춘 뒤 미리보기를 묻기까지(끌기 · 타자 중에는 묻지 않음). */
  const PREVIEW_WAIT_MS = 250;
  /** 칸이 그대로여도 미리보기를 다시 묻는 박자 — 호가 거리 · 가용 · 추격 상한은 움직인다. */
  const PREVIEW_REFRESH_MS = 15_000;

  /** 상자가 이 종목에 붙었나(종목분석이 보는 종목) · 펼쳐져 주문 창인가. */
  const docked = $derived(orderDraft.market === market && orderDraft.symbol === symbol);
  const shown = $derived(docked && orderDraft.open);
  const title = $derived(name ?? symbol);
  const sell = $derived(orderDraft.side === 'SELL');

  // 보는 종목이 바뀌면 상자를 그 종목에 붙인다(다른 종목이면 칸을 비움 — 펼침 · 접힘은 그대로).
  $effect(() => {
    void [market, symbol];
    untrack(() => orderDraft.bind(market, symbol, prefill));
  });
  // 펼친 채로 붙었는데(기억한 펼침 · 종목 이동) 러너 시나리오의 손절 자리가 뒤에 오면 빈 손절 칸만 채운다 — 사람이 지운 칸은 다시
  // 채우지 않는다(손절 자리 값이 바뀔 때만 돈다 — prefill 은 시세마다 새 객체라 값만 따로 받는다).
  const stopHint = $derived(prefill.stop);
  $effect(() => {
    const hint = stopHint;
    if (!hint) return;
    untrack(() => {
      if (shown && orderDraft.stop === '') orderDraft.stop = hint;
    });
  });

  // 명령 표면(주문 계좌)은 접힌 상자도 쓴다 — 고른 계좌의 보유 수량.
  $effect(() => {
    if (!docked) return;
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
  /** 명령 표면을 못 받은 까닭(받는 중이면 null) — '읽는 중'으로 덮지 않게. */
  const cmdFail = $derived(
    commandDesk.state.kind === 'error'
      ? `명령 표면을 받지 못함 — ${commandDesk.state.error.code} ${commandDesk.state.error.message}`
      : commandDesk.state.kind === 'off'
        ? commandDesk.state.reason
        : null,
  );
  const accounts = $derived<OrderAccount[]>(cmd?.order_accounts.filter((a) => a.market === market) ?? []);
  const acct = $derived<OrderAccount | null>(accounts.find((a) => a.account_id === orderDraft.account) ?? defaultOrderAccount(accounts, market));
  const liveRow = $derived(acct?.lane === 'LIVE' ? (liveModel?.data.accounts.find((l) => l.account_id === acct.account_id) ?? null) : null);
  const liveOn = $derived(liveRow?.approval === 'ON');

  $effect(() => {
    // 고른 계좌가 목록에 없으면(처음 · 시장이 바뀜) 그 시장의 모의계좌(기본 — 정민님 2026-10-21).
    if (acct && orderDraft.account !== acct.account_id) orderDraft.account = acct.account_id;
  });

  // ── 고른 계좌의 장부(보유 로트 · 미체결 · 장부 현금) ──
  let book = $state.raw<RuntimeAccountEnvelope | null>(null);
  // 장부를 읽지 못한 까닭(G2-T3 M5) — 실패를 '보유 로트 없음'으로 보이지 않게. 다음 읽기가 되면 지운다.
  let bookFail = $state.raw<RequestError | null>(null);
  let bookSeq = 0;
  function loadBook(account: string): void {
    const mine = ++bookSeq;
    void requestJson(accountPath(market, account), { method: 'GET' }, parseRuntimeAccount).then((got) => {
      if (mine !== bookSeq) return;
      if (got.ok) {
        book = got.value;
        bookFail = null;
      } else bookFail = got.error;
    });
  }
  // 접힌 상자도 보유 수량을 보인다 — 접혀 있는 동안은 느린 박자로.
  $effect(() => {
    const id = acct?.account_id;
    if (!docked || !id) return;
    const every = shown ? BOOK_MS : BOOK_IDLE_MS;
    untrack(() => {
      if (book?.data.account?.account_id !== id) {
        book = null;
        bookFail = null;
      }
      loadBook(id);
    });
    const timer = setInterval(() => loadBook(id), every);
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
  /** 매수 1호가 이하인 익절 줄 — 적용되면 곧바로 닿아 매도가 나간다(막지 않고 블록 머리에 짧게). */
  const tpNearWhy = $derived.by((): string | null => {
    const bid = quote?.bid ? priceOf(quote.bid) : null;
    if (bid === null) return null;
    return orderDraft.tps.some((l) => {
      const p = priceOf(l.price);
      return p !== null && p <= bid;
    })
      ? '매수1 이하 — 바로 나감'
      : null;
  });

  function fireTp(retire: boolean): Promise<void> | null {
    const t = orderDraft.tpMove;
    const g = retire ? tpRetireGate : tpGate;
    if (!g.ok || !t || !tpLot || !acct || !cmd?.csrf_token) return null;
    tpSend?.dispose();
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    tpSend = send;
    return send.send(cmd.csrf_token, {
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
  const cleanText = (l: { price: string; qty: string }) => ({ price: l.price.replace(/,/g, '').trim(), qty: l.qty.replace(/,/g, '').trim() });
  /** 옛 한 주문 꼴인 매수인가(한 차수 · 손절 한 줄 = 차수 · 익절 0–1 줄 = 차수 · 무효 없음, 또는 추가 한 차수). */
  const simple = $derived(simpleBuy({ add: lots.length > 0, legs: orderDraft.legs, stops: orderDraft.entryStops, tps: orderDraft.entryTps, invalidation: orderDraft.buyInval }));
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

  function fireRaise(): Promise<void> | null {
    const r = orderDraft.raise;
    if (!raiseGate.ok || !r || !raiseLot || !acct || !cmd?.csrf_token) return null;
    raiseSend?.dispose();
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    raiseSend = send;
    return send.send(cmd.csrf_token, {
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
  const draftRaw = $derived(orderDraft.draft());
  const rBp = $derived(orderDraft.basis === 'RISK_R' ? rBpOf(orderDraft.rText) : null);
  const tifs = $derived(acct ? tifChoices(acct.venue, market) : ['DAY' as const]);
  $effect(() => {
    if (!tifs.includes(orderDraft.tif)) orderDraft.tif = 'DAY';
  });

  // ── 서버 미리보기(호가 단위 · 제한폭 · 수수료 · 증권사 현금 · 추격 상한 · 수량) — 칸이 멈춘 뒤, 한 번에 하나 ──
  const lineReady = (l: { price: string; qty: string }) => priceOk(l.price) && /^\d+$/.test(l.qty) && Number(l.qty) > 0;
  const legsReady = $derived(orderDraft.legs.length > 0 && orderDraft.legs.map(cleanText).every(lineReady));
  const previewQuery = $derived.by((): OrderPreviewQuery | null => {
    const account = acct?.account_id;
    if (!account) return null;
    const limit = orderDraft.limit.trim();
    const qty = orderDraft.qty.trim();
    const entry = !sell && !orderDraft.add;
    // 청산(전량)은 수량 칸이 없다 — 가용(그 로트의 매도 가능 수량)만 본다.
    const exit = sell && orderDraft.sellAll;
    return {
      market,
      symbol,
      account,
      side: orderDraft.side,
      price: priceOk(limit) ? limit : null,
      // 수량 기준은 기준마다 그 값 하나 — RISK_R 은 서버 위험 단위가 생기면 같은 자리에 더한다(QTY_BASES).
      basis: exit ? null : orderDraft.basis,
      qty: !exit && /^\d+$/.test(qty) && Number(qty) > 0 ? qty : null,
      pct_bp: exit ? null : orderDraft.pctBp,
      r_bp: exit || sell ? null : rBp,
      amount: !exit && amountFormatOk(market, orderDraft.amount) ? orderDraft.amount.trim() : null,
      // 매도 = 파는 로트, 추가 매수 = 그 로트(서버가 로트의 손절로 손실을 셈 — stop_line · playbook 과 함께 보내면 422).
      position_id: sell || adding ? (lot?.position_id ?? null) : null,
      playbook: entry ? orderDraft.playbook : null,
      stop_line: entry && simple && priceOk(orderDraft.stop) ? orderDraft.stop.trim() : null,
      // 줄 기반(T2 계약 10-19) — 옛 한 주문 꼴이 아니면 차수 · 손절 줄 · 익절 줄 · 무효를 싣는다(서버가 risk.lines · 표 전체 문 판정).
      // 칠하던 줄(빈 가격 · 수량)은 싣지 않는다 — 서버는 `<가격>:<수량>` 이 아니면 422. 차수가 하나라도 덜 차면 줄 칸 전부 뺀다(손절 · 익절 ·
      // 무효는 차수와 함께만).
      ...(!sell && !simple && legsReady
        ? {
            legs: orderDraft.legs.map(cleanText),
            stops: orderDraft.add ? [] : orderDraft.entryStops.map(cleanText).filter(lineReady),
            tps: orderDraft.add ? [] : orderDraft.entryTps.map(cleanText).filter(lineReady),
            invalidation: orderDraft.add || orderDraft.buyInval === null || !priceOk(orderDraft.buyInval.replace(/,/g, '').trim()) ? null : orderDraft.buyInval.replace(/,/g, '').trim(),
          }
        : {}),
    };
  });
  const wantPath = $derived(previewQuery ? orderPreviewPath(previewQuery) : null);
  /** 받은 미리보기와 그 질의 주소 — 주소가 지금 칸의 주소와 같을 때만 "지금 칸의 답"(fresh). */
  let preview = $state.raw<{ path: string; env: OrderPreviewEnvelope } | null>(null);
  let previewFail = $state.raw<{ path: string; error: RequestError } | null>(null);
  let inFlight: string | null = null;
  let queued: string | null = null;
  let alive = true;
  onDestroy(() => (alive = false));
  function ask(path: string): void {
    if (inFlight !== null) {
      queued = path;
      return;
    }
    inFlight = path;
    void requestJson(path, { method: 'GET' }, parseOrderPreview).then((got) => {
      inFlight = null;
      if (!alive) return;
      if (got.ok) {
        preview = { path, env: got.value };
        if (previewFail?.path === path) previewFail = null;
      } else {
        previewFail = { path, error: got.error };
      }
      const next = queued;
      queued = null;
      if (next !== null && next !== path) ask(next);
    });
  }
  $effect(() => {
    // 종목이 바뀌면 앞 종목의 답을 지운다.
    void [market, symbol];
    preview = null;
    previewFail = null;
  });
  $effect(() => {
    const path = wantPath;
    if (!shown || !path) return;
    const timer = setTimeout(() => ask(path), PREVIEW_WAIT_MS);
    const again = setInterval(() => ask(path), PREVIEW_REFRESH_MS);
    return () => {
      clearTimeout(timer);
      clearInterval(again);
    };
  });
  /** 그릴 미리보기(고른 계좌의 것 — 지금 칸의 답이 아니면 흐리게). */
  const pv = $derived(preview && preview.env.data.account_id === acct?.account_id ? preview.env.data : null);
  const fresh = $derived(pv !== null && preview?.path === wantPath);
  const failNow = $derived(previewFail !== null && previewFail.path === wantPath ? previewFail.error : null);
  const sz = $derived(pv?.sizing ?? null);
  /** 지금 칸에 대한 서버 수량 답 — 확인 · 금액 재확인 판단은 이것으로만. */
  const szNow = $derived(fresh ? sz : null);

  // ── 지정가 기본값 = 서버 default_price(바로 체결되는 쪽 최우선 호가, 사람이 고치기 전까지 한 번) ──
  const defaultPrice = $derived(pv && pv.inputs.side === orderDraft.side ? pv.default_price : null);
  const bestFill = $derived(defaultPrice?.price ?? null);
  $effect(() => {
    const best = bestFill;
    if (!shown || !orderDraft.limitAuto || !best) return;
    untrack(() => orderDraft.fillLimit(trimDecimal(best)));
  });

  /** 서버로 보낼 칸 — R 기준이면 지금 칸에 대한 미리보기의 주 수(SHARES 로 나감). */
  const draft = $derived(orderDraft.basis === 'RISK_R' ? { ...draftRaw, riskQty: szNow?.basis === 'RISK_R' ? szNow.qty : null } : draftRaw);

  /** 서버 거부 코드 → 사유 레지스트리 말 + 서버 문장(모르는 코드는 서버 문장만). */
  function refusalText(e: { code: string; message: string }): string {
    const t = term('orderRefusal', e.code);
    return t?.known && t.text !== e.message ? `${t.text} — ${e.message}` : e.message;
  }


  // ── 수량 세 칸(주 · 금액 · 가용 %) — 기준 칸은 사람 값, 나머지는 서버 답 ──
  const steps = $derived<SizingStep[]>(
    sz?.steps ?? STEP_MARKS_BP.map((bp) => ({ pct_bp: bp, qty: null, qty_blank_reason: sz?.steps_blank_reason ?? null, cash_needed: null, cash_needed_blank_reason: null })),
  );
  /** 서버 가용(현금 · 주) 한 줄. */
  function capacityText(c: { amount: string; unit: string }): string {
    return c.unit === 'SHARES' ? `${decimalText(trimDecimal(c.amount))}주` : moneyText(trimDecimal(c.amount), c.unit);
  }
  /** 서버 금액(계좌 통화 — 가용의 단위, 없으면 수수료 칸의 통화). */
  const ccy = $derived(sz?.capacity && sz.capacity.unit !== 'SHARES' ? sz.capacity.unit : (pv?.fee?.currency ?? null));
  function money(v: string): string {
    return moneyText(trimDecimal(v), ccy);
  }
  function sizedText(z: ReceiptSized): string {
    const asked = z.basis === 'CASH_PCT' && z.pct_bp !== null ? `가용의 ${bpText(z.pct_bp)}` : z.amount !== null ? `금액 ${decimalText(trimDecimal(z.amount))}` : say('orderQtyBasis', z.basis, z.basis);
    return `서버가 정한 수량 ${z.qty}주 — ${asked} · 지정가 ${trimDecimal(z.price)} · 가용 ${capacityText(z.capacity)}${z.cash_needed ? ` · 필요 현금 ${decimalText(trimDecimal(z.cash_needed))}` : ''} · ${kstStamp(z.sized_at, now.ms)}`;
  }

  // ── 확인 단계(금액 · 호가 거리) ──
  const amountConfirmNeeded = $derived(
    acct ? (orderDraft.tab === 'buy' && !simple ? needsAmountConfirmLines(acct.lane, market, orderDraft.legs) : needsAmountConfirm(acct.lane, draft, szNow?.notional ?? null)) : false,
  );
  /**
   * 호가 거리 확인을 받는가 — 서버 `sizing.deviation_confirm_required`(주문 문 자신의 규칙) 그대로. 미리보기를 받지 못했을 때만 창이
   * 확인을 받는다(서버가 말하지 못한 경우 — 주문 문이 받는 순간 다시 정한다).
   */
  const devNeeded = $derived(szNow ? szNow.deviation_confirm_required === true : failNow !== null);
  let amountOk = $state(false);
  let devOk = $state(false);
  $effect(() => {
    // 칸이 바뀌면 확인을 다시 받고, 끝난 앞 주문의 밀기 손잡이는 새 주문용으로 돌린다.
    void [orderDraft.qty, orderDraft.amount, orderDraft.pctBp, orderDraft.basis, orderDraft.limit, orderDraft.side, orderDraft.sellAll, acct?.account_id];
    amountOk = false;
    devOk = false;
    untrack(() => {
      if (pending && (pending.refused || pending.receipt?.settled)) {
        pending = null;
        slideGen += 1;
      }
    });
  });
  // 호가 거리 확인은 사람이 체크했을 때만 주문에 싣는다(`confirm_deviation`, 스위치 SEND_CONFIRM_DEVIATION).
  const built = $derived(
    !acct
      ? null
      : orderDraft.tab === 'buy' && !simple
        ? lineBuyFieldsOf({
            market,
            venue: acct.venue,
            tif: orderDraft.tif,
            instrumentId,
            add: orderDraft.add,
            legs: orderDraft.legs,
            stops: orderDraft.entryStops,
            tps: orderDraft.entryTps,
            invalidation: orderDraft.buyInval,
            playbook: orderDraft.playbook,
            confirmHighValue: amountConfirmNeeded && amountOk,
            confirmDeviation: devNeeded && devOk,
          })
        : fieldsOf(draft, acct.venue, instrumentId, amountConfirmNeeded && amountOk, devNeeded && devOk),
  );
  /** 금액 재확인 글 — 서버 값(또는 사람이 적은 주 · 금액)으로만. */
  const amountLine = $derived.by((): string => {
    if (market !== 'KR') return '미장 주문은 원화 금액을 화면이 정하지 못해 한 번 더 확인';
    if (orderDraft.basis === 'SHARES' && orderDraft.qty && orderDraft.limit) return `${orderDraft.qty}주 × ${orderDraft.limit}원 (1억 원 이상)`;
    if (orderDraft.basis === 'AMOUNT' && orderDraft.amount) return `금액 ${decimalText(orderDraft.amount.trim())}원 (1억 원 이상)`;
    if (szNow?.notional && szNow.qty) return `${szNow.qty}주 × ${orderDraft.limit}원 = ${money(szNow.notional)} (1억 원 이상 — 서버가 받는 순간 다시 정함)`;
    return '금액을 서버가 아직 정하지 않은 주문 · 청산은 한 번 더 확인';
  });

  let sends = $state.raw<{ send: CommandSend; label: string; note: string | null }[]>([]);
  onDestroy(() => sends.forEach((s) => s.send.dispose()));
  /** 실거래 밀어서 확정 — 보낸 그 명령의 영수증 phase 를 따른다(끝나면 칸을 고칠 때 새 손잡이). */
  let pending = $state.raw<CommandSend | null>(null);
  /** 밀기 손잡이의 세대 — 보낸 손잡이는 그대로 영수증을 따르고, 끝난 뒤 칸을 고치면 새 손잡이(보낸 순간 다시 만들지 않는다). */
  let slideGen = $state(0);

  /** 보낼 수 있나 — 서버 계좌 줄의 그 명령 칸 · 대상 · revision · 칸 · 미리보기 · 사유 · 실거래 켜짐 · 확인. 아니면 그 한 줄. */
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
    if ((sell || adding) && !lot) return { ok: false, why: '이 계좌에 이 종목의 보유 로트가 없음' };
    if (orderDraft.side === 'BUY' && !adding && acct.revision === null) return { ok: false, why: `현재 revision 값 없음 — ${reasonText(acct.revision_blank_reason)}` };
    // 주문 문 판정은 서버 미리보기의 `door`(러너 문 규칙 그대로, G2-T3 L5) — 화면은 규칙을 다시 판정하지 않는다.
    if (fresh && pv?.door?.verdict === 'REFUSED') return { ok: false, why: pv.door.text };
    // 서버가 지금 칸으로 호가 거리 · 수량을 본 뒤에 보낸다(못 받으면 그 사유와 확인 하나로).
    if (!fresh && !failNow) return { ok: false, why: '미리보기를 받는 중 — 서버가 호가 거리 · 수량을 본 뒤 보낸다' };
    if (szNow && orderDraft.basis !== 'SHARES' && !(sell && orderDraft.sellAll) && szNow.qty === null) return { ok: false, why: reasonText(szNow.qty_blank_reason) };
    if (devNeeded && !devOk) return { ok: false, why: '지정가를 한 번 더 확인한다 — 최우선 호가에서 멀다' };
    if (amountConfirmNeeded && !amountOk) return { ok: false, why: '금액을 한 번 더 확인한다' };
    if (reason.trim() === '') return { ok: false, why: '사유를 적는다(원장 옆 사유 기록에 남는다)' };
    if (!cmd.csrf_token) return { ok: false, why: reasonText(cmd.blank_reason) };
    return { ok: true, why: null };
  });

  function fire(): Promise<void> | null {
    if (!gate.ok || !acct || !built?.ok || !cmd?.csrf_token) return null;
    const token = cmd.csrf_token;
    // 매도 · 추가 매수는 보유 로트가 대상(그 로트의 revision), 신규 매수는 계좌(SYSTEM, 계좌 제어 revision).
    const onLot = sell || adding ? lot : null;
    const target = onLot ? { kind: 'POSITION', id: onLot.position_id } : acct.target;
    const revision = onLot ? onLot.state_revision : acct.revision;
    if (revision === null) return null;
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    const verb = sell ? (built.kind === 'EXIT' ? '청산' : '줄이기') : adding ? '추가 매수' : '매수';
    const note = restingSellNote(acct.lane, orderDraft) ? RESTING_SELL_NOTE : null;
    const viaR = orderDraft.basis === 'RISK_R' && built.fields.qty ? ` · R ${orderDraft.rText} 로 정한 ${built.fields.qty}주(주 수로 보냄)` : '';
    sends = [{ send, label: `${verb} · ${acct.account_id}${viaR}`, note }, ...sends].slice(0, RECEIPTS);
    pending = send;
    return send.send(token, {
      command_id: send.commandId,
      kind: built.kind,
      target,
      expected_revision: revision,
      reason: reason.trim(),
      ...(onLot ? { account: acct.account_id } : {}),
      payload: built.fields,
    });
  }

  // ── 상자 옮기기(PC — 손잡이 ⋮⋮ 를 끌어서 · 화살표 키) · 아래 시트(폰 — 손잡이를 끌어 전체 · 접기) ──
  const PHONE = '(max-width: 760px)';
  const phone = (): boolean => typeof window !== 'undefined' && window.matchMedia(PHONE).matches;
  /** 화살표 키 한 번에 옮기는 거리(px). */
  const NUDGE_PX = 16;
  let box = $state<HTMLElement | null>(null);
  let boxW = $state(0);
  let boxH = $state(0);
  let viewW = $state(typeof window !== 'undefined' ? window.innerWidth : 0);
  let viewH = $state(typeof window !== 'undefined' ? window.innerHeight : 0);
  let grab: { dx: number; dy: number } | null = null;
  /** 상자 왼쪽 위를 화면 안으로 묶는다(상자 전체가 보이게). */
  function clampPos(x: number, y: number): { x: number; y: number } {
    return { x: Math.round(Math.max(0, Math.min(viewW - boxW, x))), y: Math.round(Math.max(0, Math.min(viewH - boxH, y))) };
  }
  function down(e: PointerEvent): void {
    if (!box || phone() || e.button !== 0) return;
    const r = box.getBoundingClientRect();
    grab = { dx: e.clientX - r.left, dy: e.clientY - r.top };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    e.preventDefault();
  }
  function move(e: PointerEvent): void {
    if (!grab) return;
    const p = clampPos(e.clientX - grab.dx, e.clientY - grab.dy);
    orderDraft.place(p.x, p.y, viewW, viewH);
  }
  function up(): void {
    grab = null;
  }
  function nudge(e: KeyboardEvent): void {
    const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!step || !box || phone()) return;
    e.preventDefault();
    const r = box.getBoundingClientRect();
    const p = clampPos(r.left + step[0] * NUDGE_PX, r.top + step[1] * NUDGE_PX);
    orderDraft.place(p.x, p.y, viewW, viewH);
  }
  let sheetFull = $state(false);
  let sheetGrab: { y: number } | null = null;
  let sheetDragged = false;
  function sheetDown(e: PointerEvent): void {
    sheetGrab = { y: e.clientY };
    sheetDragged = false;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }
  function sheetUp(e: PointerEvent): void {
    if (!sheetGrab) return;
    const dy = e.clientY - sheetGrab.y;
    sheetGrab = null;
    if (Math.abs(dy) < 40) return;
    sheetDragged = true;
    if (dy < 0) sheetFull = true;
    else if (sheetFull) sheetFull = false;
    else orderDraft.setOpen(false);
  }
  function sheetTap(): void {
    // 끌기 끝의 click 은 무시 — 손잡이를 누르기만 하면 전체 ↔ 85vh.
    if (sheetDragged) {
      sheetDragged = false;
      return;
    }
    sheetFull = !sheetFull;
  }
  // 기억한 자리(D6 B) — 없으면 화면 오른쪽 아래. 펼치거나 접어 크기가 바뀌거나 화면을 줄였으면 상자 전체가 보이게 안으로 당긴다(저장값은
  // 그대로, 다음 끌기에 바뀐다).
  // 차트 가격축을 덮지 않게(정민님 10-19 "주문 창이 차트 아래를 가림") — 작업 차트 상자의 오른쪽 끝(화면 x, 차트가 크기 바뀔 때마다 알림).
  // 세로 스크롤로는 바뀌지 않는다.
  const chartRight = $derived(orderDraft.chartRight);
  /** 왼쪽 x 를 차트 오른쪽 끝 밖으로 민다(화면 안에 들어갈 때만 — 못 들어가면 화면 오른쪽 끝에 붙여 덮는 폭을 가장 작게). */
  function besideChart(x: number): number {
    if (chartRight === null || x >= chartRight + DOCK_GAP) return x;
    return Math.round(Math.max(0, Math.min(chartRight + DOCK_GAP, viewW - boxW)));
  }
  /** 화면 가장자리 · 차트와의 띄움(px). */
  const DOCK_GAP = 12;
  // 기억한 자리(D6 B) — 없으면 화면 오른쪽 아래(차트 가격축 밖). 펼치거나 접어 크기가 바뀌거나 화면을 줄였으면 상자 전체가 보이게 안으로
  // 당기고, 화면 크기가 기억할 때와 달라 차트 위에 오게 됐으면 차트 밖으로 민다(저장값은 그대로, 다음 끌기에 바뀐다). 끄는 동안은 손 그대로.
  /** 차트 옆 빈자리가 이 폭 이상이면 상자를 그 폭으로 좁혀 차트 옆에 둔다(이름은 말줄임 없이 낱말 사이에서 줄바꿈 — `.nm`). */
  const MIN_FIT = 280;
  const fit = $derived.by(() => {
    if (chartRight === null) return null;
    const room = Math.floor(viewW - chartRight - 2 * DOCK_GAP);
    return room >= MIN_FIT ? room : null;
  });
  /** 자리 글(왼쪽 위) — 차트 옆(가격축 밖)에 놓이면 그 빈자리 폭으로 좁힌다. */
  function placed(x: number, y: number): string {
    const beside = fit !== null && chartRight !== null && x >= chartRight;
    const w = beside && fit !== null ? Math.min(boxW, fit) : boxW;
    const at = { x: Math.round(Math.max(0, Math.min(viewW - w, x))), y: Math.round(Math.max(0, Math.min(viewH - boxH, y))) };
    return `left:${at.x}px;top:${at.y}px${beside ? `;max-width:${fit}px` : ''}`;
  }
  const where = $derived.by(() => {
    const p = orderDraft.pos;
    if (!p) {
      // 접힌 상자의 처음 자리 = 상단 바 바로 아래 오른쪽 — 페이지 머리 줄 · 따라오는 서브탭 줄(차트 · 호가·체결 · 종목정보)의 오른쪽 빈자리.
      // 2026-11-02 화면 점검: 오른쪽 아래 처음 자리가 1707 에서 오른쪽 열의 '다음 일정' · 프로그램 매매 표를 덮었다. 펼친 창은 그대로 오른쪽 아래.
      if (!orderDraft.open) return `right:${DOCK_GAP}px;top:calc(var(--masthead-h) + var(--vv-top) + 6px)`;
      if (!boxW || !boxH) return `right:${DOCK_GAP}px;bottom:${DOCK_GAP}px`;
      const w = fit !== null ? Math.min(boxW, fit) : boxW;
      return placed(besideChart(viewW - w - DOCK_GAP), viewH - boxH - DOCK_GAP);
    }
    const resized = p.vw === null || p.vh === null || p.vw !== viewW || p.vh !== viewH;
    return placed(resized ? besideChart(p.x) : p.x, p.y);
  });

  // 접힌 상자의 보유 — 고른 계좌 장부의 이 종목 로트 수량 합(장부 값 그대로 더함). 못 말하면 까닭을.
  const heldLine = $derived.by((): { text: string; why: string | null } => {
    if (!acct) return cmd ? { text: '주문 계좌 없음', why: reasonText(cmd.order_accounts_blank_reason) } : cmdFail ? { text: '계좌 못 읽음', why: cmdFail } : { text: '계좌 읽는 중', why: null };
    if (!book) return { text: bookFail ? '장부 못 읽음' : '장부 읽는 중', why: bookFail ? `${acct.account_id} — 계좌 장부를 읽지 못함: ${refusalText(bookFail)}` : null };
    if (book.data.lots === null) return { text: '보유 못 읽음', why: reasonText(book.data.book_blank_reason) };
    if (instrumentIds.length === 0) return { text: '보유 못 맞춤', why: '러너 종목 id 가 없어 장부 로트를 이 종목에 맞춰 볼 수 없음' };
    if (lots.length === 0) return { text: '보유 없음', why: `${acct.account_id} 장부` };
    const sum = lots.reduce((s, l) => s + Number(l.qty), 0);
    if (!Number.isFinite(sum)) return { text: '보유 못 읽음', why: `${acct.account_id} 장부의 로트 수량이 수가 아님` };
    return { text: `보유 ${decimalText(trimDecimal(sum.toFixed(6)))}주`, why: `${acct.account_id} 장부 · 로트 ${lots.length}` };
  });
  const verb = $derived(orderDraft.side === 'BUY' ? (adding ? '추가 매수' : '매수') : orderDraft.sellAll ? '전부 매도(청산)' : '일부 매도');

  // ── 매도 자리(ui.sell_slot.v1, T2.5) — 고른 계좌 · 이 종목의 걸린 매도 하나 · 익절선 · 손절선 ──
  let slotEnv = $state.raw<SellSlotEnvelope | null>(null);
  let slotFail = $state.raw<RequestError | null>(null);
  let slotSeq = 0;
  function loadSlots(): void {
    const mine = ++slotSeq;
    void requestJson(sellSlotPath(market, symbol), { method: 'GET' }, parseSellSlots).then((got) => {
      if (mine !== slotSeq) return;
      if (got.ok) {
        slotEnv = got.value;
        slotFail = null;
      } else slotFail = got.error;
    });
  }
  $effect(() => {
    void [market, symbol];
    if (!shown) return;
    untrack(() => {
      slotEnv = null;
      slotFail = null;
      loadSlots();
    });
    const timer = setInterval(loadSlots, BOOK_MS);
    return () => clearInterval(timer);
  });
  // 보낸 주문의 영수증이 끝나면 매도 자리를 다시 읽는다(익절 주문이 거둬지고 사람 매도가 자리를 차지하는 것을 바로 보인다).
  const lastSettled = $derived(sends[0]?.send.receipt?.settled === true);
  $effect(() => {
    if (lastSettled && shown) untrack(loadSlots);
  });
  const mySlots = $derived((slotEnv?.data.slots ?? []).filter((s) => s.account_id === acct?.account_id && ids.has(s.instrument_id)));
  // ── 줄 기반 주문 창(정민님 10-19 확정 — 시안 OrderTicket · LineOrder · T2 계약 10-19) ─────────────────────────────────────────────
  // 칸은 '내 줄' 목록(orderDraft 의 legs · entryStops · entryTps · buyInval · sellNow · tps · stops · sellInval). 매수 탭 = NEW_ENTRY · ADD
  // 하나(옛 한 주문 꼴이면 옛 칸 — 새 서버도 한 차수로 받음, 아니면 legs · stop_lines · tp_lines · invalidation_line), 매도 탭 = LOT_LINES
  // 하나(바뀐 블록) + 지금 팔기(REDUCE · EXIT). 줄마다 손익 · 본절가 · 다 나가면 · 호가 단위 표는 서버(`lines` · `risk.lines` · tick_table).
  const lotQty = $derived(lot ? (qtyOf(trimDecimal(lot.qty)) ?? 0) : 0);
  const legTotal = $derived(totalQty(orderDraft.legs));
  const LANE_LABEL: Readonly<Record<string, string>> = { PAPER: '모의계좌', LIVE: '실거래(토스)' };
  const PLAYBOOK_SHORT: Readonly<Record<string, string>> = { none: '직접', PB_PULL: '눌림목', PB_BRK: '돌파' };
  /** 고른 로트의 매도 자리 항목(`lots[]`, T2 계약) — 그 전 서버는 없음(undefined). */
  const lotEntry = $derived(lot ? mySlots.flatMap((s) => s.lots).find((l) => l.position_id === lot.position_id) : undefined);
  /** 고른 로트의 서버 줄 — 그 전 서버 · 줄을 못 낸 로트는 null. */
  const lotLinesNow = $derived(lotEntry?.lines ?? null);
  /** 새 서버가 이 로트의 줄을 내지 못한 까닭(수수료표 없음 · 보유 진입 수수료 못 읽음 등) — 줄 바꾸기를 막는다(매도 자리 행 수량은 TP1 guard 몫을 뺀 값이라 보낼 수 없음). */
  const lotLinesWhy = $derived(lotEntry && !lotEntry.lines ? (lotEntry.lines_blank_reason ?? '로트 줄 없음') : null);
  /** 손절 · 익절 줄이 덮는 수량 = 서버 `line_qty`(보유 + 대기 차수), 줄이 없으면 보유. */
  const lineQty = $derived(lotLinesNow?.line_qty ? (qtyOf(trimDecimal(lotLinesNow.line_qty)) ?? lotQty) : lotQty);
  const lineWord = $derived(lineQty > lotQty ? '보유+차수' : '보유');
  /** 로트의 대기 차수(사람 · 시스템) — 시스템 사다리 칸은 사람의 차수로 세지 않는다. */
  const lotWaiting = $derived.by(() => {
    const open = (lotLinesNow?.legs ?? []).filter((g) => g.state === 'PLANNED' || g.state === 'WORKING');
    return { person: open.filter((g) => g.who !== 'SYSTEM').length, system: open.filter((g) => g.who === 'SYSTEM').length, carried: open.filter((g) => g.carried).length };
  });

  // ── 호가 단위(서버 tick_table) — 줄마다 ▲▼. 표가 없으면 꺼짐(가격은 직접). ──
  const tickTable = $derived(pv?.tick_table ?? null);
  const tickWhy = $derived(tickTable ? null : '호가 단위 표를 아직 받지 못함 — 가격은 직접');
  function stepper(get: () => string, set: (v: string) => void): ((dir: 1 | -1) => void) | null {
    if (!tickTable) return null;
    return (dir) => {
      const next = tickMove(tickTable, get(), dir);
      if (next !== null) set(next);
    };
  }

  // 보유가 있으면 매도 탭, 없으면 매수 탭으로 연다(장부를 읽은 뒤 — 사람이 고르면 그대로).
  $effect(() => {
    const has = lots.length > 0;
    if (!book) return;
    untrack(() => {
      if (!orderDraft.tabChosen) orderDraft.tab = has ? 'sell' : 'buy';
    });
  });

  // 매도 탭의 서버 줄 — 로트의 줄(`lines`: 손절 줄과 바닥 · 익절 줄 · 무효), 없으면 매도 자리의 손절선 · 사람 익절선, 그것도 없으면 로트의
  // 손절 · 익절선(로트 전부).
  $effect(() => {
    const l = lot;
    const a = acct;
    if (!l || !a) return;
    const lines = lotLinesNow;
    const slots = mySlots;
    let stops: { price: string; qty: string; floor?: string | null }[];
    let tps: { price: string; qty: string }[];
    let inval: string | null = null;
    if (lines) {
      stops = lines.stop_lines.map((s) => ({ price: trimDecimal(s.price), qty: trimDecimal(s.qty), floor: s.floor ? trimDecimal(s.floor) : null }));
      tps = lines.tp_lines.filter((t) => t.status !== 'FILLED').map((t) => ({ price: trimDecimal(t.price), qty: trimDecimal(t.qty) }));
      inval = lines.invalidation ? trimDecimal(lines.invalidation.price) : null;
    } else {
      const stopRows = slots.flatMap((s) => s.stops.filter((st) => st.position_id === l.position_id));
      const tpRows = slots.flatMap((s) => s.take_profits.filter((t) => t.position_id === l.position_id && t.kind === 'HUMAN_TP'));
      stops = stopRows.length ? stopRows.map((st) => ({ price: trimDecimal(st.price), qty: trimDecimal(st.qty), floor: st.floor ? trimDecimal(st.floor) : null })) : l.stop ? [{ price: trimDecimal(l.stop), qty: trimDecimal(l.qty) }] : [];
      tps = tpRows.length ? tpRows.map((t) => ({ price: trimDecimal(t.line), qty: trimDecimal(t.qty_on_touch) })) : l.tp_line ? [{ price: trimDecimal(l.tp_line), qty: trimDecimal(l.qty) }] : [];
    }
    const key = `${a.account_id}:${l.position_id}:${l.state_revision}:${lines ? 'lines' : slotEnv ? 'slot' : 'book'}`;
    untrack(() => orderDraft.setBase({ key, tps, stops, inval }));
  });

  // 빈 가격 칸은 실시간 호가로 한 번 — 매수 1차 = 매도 1호가(장 닫힘이면 마지막 가격), 지금 팔기 = 매수 1호가.
  $effect(() => {
    const ask = quote?.ask ?? quote?.price ?? null;
    if (!ask) return;
    untrack(() => {
      if (orderDraft.legs[0] && orderDraft.legs[0].price === '') orderDraft.legs = [{ ...orderDraft.legs[0], price: trimDecimal(ask) }, ...orderDraft.legs.slice(1)];
    });
  });
  $effect(() => {
    const bid = quote?.bid ?? null;
    if (!bid) return;
    untrack(() => {
      if (orderDraft.sellNow.price === '') orderDraft.sellNow = { ...orderDraft.sellNow, price: trimDecimal(bid) };
    });
  });
  // 진입 손절이 한 줄이면 그 수량 = 차수 합계(정민님 10-19: 빈칸 두지 않음). 여러 줄이면 사람이 나눈다.
  $effect(() => {
    const total = legTotal;
    untrack(() => {
      if (orderDraft.entryStops.length === 1 && qtyOf(orderDraft.entryStops[0].qty) !== total) orderDraft.entryStops = [{ ...orderDraft.entryStops[0], qty: total ? String(total) : '' }];
    });
  });

  // 줄 → 한 주문 칸(미리보기 · 문 판정 · 호가 거리 · 금액 확인 · 보내기가 이 칸을 읽는다 — 줄 칸은 `built` 가 따로 만든다).
  $effect(() => {
    const tab = orderDraft.tab;
    const l0 = orderDraft.legs[0];
    const st0 = orderDraft.entryStops[0];
    const tp0 = orderDraft.entryTps[0];
    const sn = orderDraft.sellNow;
    const lp = lot?.position_id ?? null;
    const lq = lotQty;
    const isHeld = lots.length > 0;
    untrack(() => {
      orderDraft.basis = 'SHARES';
      orderDraft.limitAuto = false;
      orderDraft.limitTouched = true;
      if (lp !== null) orderDraft.sellLot = lp;
      if (tab === 'buy') {
        orderDraft.side = 'BUY';
        orderDraft.add = isHeld;
        orderDraft.limit = l0?.price.replace(/,/g, '') ?? '';
        orderDraft.qty = l0?.qty ?? '';
        orderDraft.stop = isHeld ? '' : (st0?.price.replace(/,/g, '') ?? '');
        orderDraft.tp = isHeld ? '' : (tp0?.price.replace(/,/g, '') ?? '');
        orderDraft.sellAll = false;
      } else {
        orderDraft.side = 'SELL';
        orderDraft.add = false;
        orderDraft.limit = sn.price.replace(/,/g, '');
        const q = qtyOf(sn.qty);
        orderDraft.sellAll = q !== null && lq > 0 && q >= lq;
        orderDraft.qty = orderDraft.sellAll ? '' : sn.qty;
      }
    });
  });

  // 매수 탭 블록 머리 경고 — 보내기 단추도 이 말로 막는다(빈칸 · 짧은 말).
  const buyWarn = $derived(lots.length ? null : (entryStopWarn(orderDraft.legs, orderDraft.entryStops) ?? invalWarn(orderDraft.buyInval, orderDraft.legs)));

  // 매도 탭 — 서버 줄과 달라진 블록(보낼 것).
  const sellList = $derived(
    orderDraft.base
      ? sellChanges({ sellNow: orderDraft.sellNow, tps: orderDraft.tps, stops: orderDraft.stops, inval: orderDraft.sellInval }, orderDraft.base)
      : (qtyOf(orderDraft.sellNow.qty) ?? 0) > 0
        ? sellChanges({ sellNow: orderDraft.sellNow, tps: [], stops: [], inval: null }, { tps: [], stops: [], inval: null })
        : [],
  );
  /** 이 계좌가 LOT_LINES(줄 바꾸기 한 번)를 내놓는가 — 계좌 줄의 명령(서버). 없으면 옛 손절 올림 · 익절선 한 줄로. */
  const lotLinesRow = $derived(acct?.commands.find((c) => c.kind === 'LOT_LINES') ?? null);
  /** 매도 탭의 LOT_LINES 칸(바뀐 블록만) — 없으면 null, 형식이 틀리면 그 말. */
  const lotLinesBuilt = $derived.by(() => {
    const groups = new Set(sellList.map((c) => c.group));
    if (!groups.has('stops') && !groups.has('tps') && !groups.has('inval')) return null;
    return lotLinesFieldsOf({
      stops: groups.has('stops') ? orderDraft.stops : null,
      tps: groups.has('tps') ? orderDraft.tps : null,
      invalidation: groups.has('inval') ? orderDraft.sellInval : undefined,
      lineQty,
    });
  });
  /** 옛 서버(LOT_LINES 없음)에서 바뀐 블록을 보낼 수 있는가 — 손절 한 줄 올림 · 익절 한 줄(로트 전부)만. */
  function legacyWhy(c: Change): string | null {
    if (c.group === 'sellNow') return null;
    if (c.group === 'inval') return '무효선 — 이 서버는 줄 바꾸기(LOT_LINES)를 아직 내놓지 않음';
    if (c.group === 'tps') {
      if (c.lines.length > 1) return '익절 여러 줄 — 이 서버는 줄 바꾸기(LOT_LINES)를 아직 내놓지 않음';
      if (c.lines.length === 1 && qtyOf(c.lines[0].qty) !== lotQty) return '익절 수량 ≠ 보유 — 이 서버는 줄 바꾸기(LOT_LINES)를 아직 내놓지 않음';
      return null;
    }
    const base = orderDraft.base?.stops ?? [];
    if (c.lines.length !== 1 || base.length !== 1 || qtyOf(c.lines[0].qty) !== qtyOf(base[0].qty)) return '손절 여러 줄 — 이 서버는 줄 바꾸기(LOT_LINES)를 아직 내놓지 않음';
    return null;
  }
  const sellPending = $derived.by((): string | null => {
    if (lotLinesRow) {
      if (lotLinesBuilt && lotLinesWhy) return `줄 못 읽음 — ${lotLinesWhy}`;
      if (lotLinesBuilt && !lotLinesBuilt.ok) return lotLinesBuilt.why;
      if (lotLinesBuilt && !lotLinesRow.allowed) return reasonText(lotLinesRow.blank_reason);
      return null;
    }
    return sellList.map(legacyWhy).find((w) => w !== null) ?? null;
  });

  // 사유 = 고정 문장(리드 10-19 — 서버가 감사 기록으로 요구, 창에는 사유 칸 없음).
  const reason = $derived(
    orderDraft.tab === 'buy'
      ? batchReason({ legs: orderDraft.legs.length, buyAdd: lots.length > 0, stops: lots.length ? 0 : orderDraft.entryStops.length, tps: lots.length ? 0 : orderDraft.entryTps.length, inval: !lots.length && orderDraft.buyInval !== null })
      : batchReason({
          sellNow: sellList.some((c) => c.group === 'sellNow'),
          tps: sellList.some((c) => c.group === 'tps') ? orderDraft.tps.length || 1 : 0,
          stops: sellList.some((c) => c.group === 'stops') ? orderDraft.stops.length : 0,
          inval: sellList.some((c) => c.group === 'inval'),
        }),
  );

  // ── LOT_LINES 한 번(T2 계약 — 위험 축소: 지난 revision 도 통과, 킬 · 일시정지에도 막히지 않음) ──
  let linesSend = $state.raw<CommandSend | null>(null);
  onDestroy(() => linesSend?.dispose());
  function fireLotLines(): Promise<void> | null {
    if (!lot || !acct || !cmd?.csrf_token || !lotLinesBuilt?.ok || !lotLinesRow?.allowed) return null;
    linesSend?.dispose();
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    linesSend = send;
    return send.send(cmd.csrf_token, {
      command_id: send.commandId,
      kind: 'LOT_LINES',
      target: { kind: 'POSITION', id: lot.position_id },
      expected_revision: lot.state_revision,
      reason: reason.trim(),
      account: acct.account_id,
      payload: lotLinesBuilt.fields,
    });
  }

  /**
   * 매도 탭 보내기 — 지금 팔기(REDUCE · EXIT — 로트 revision 을 그대로 요구) 먼저, 그다음 줄 바꾸기(LOT_LINES 한 번 — 계약상 움직인
   * revision 도 통과, 옛 서버면 손절 올림 · 익절선 한 줄). 앞 명령이 거절되면 멈춘다.
   */
  let batching = $state(false);
  async function sendSell(): Promise<void> {
    if (batching || !lot || sellPending) return;
    batching = true;
    try {
      const steps: (() => { p: Promise<void> | null; send: () => CommandSend | null })[] = [];
      const groups = new Set(sellList.map((c) => c.group));
      if (groups.has('sellNow')) steps.push(() => ({ p: fire(), send: () => pending }));
      if (lotLinesRow && lotLinesBuilt?.ok) steps.push(() => ({ p: fireLotLines(), send: () => linesSend }));
      else
        for (const c of sellList) {
          if (c.group === 'tps') {
            steps.push(() => {
              orderDraft.tpMove = { position_id: lot.position_id, price: c.lines[0]?.price ?? '' };
              return { p: fireTp(c.lines.length === 0), send: () => tpSend };
            });
          } else if (c.group === 'stops') {
            steps.push(() => {
              orderDraft.raise = { position_id: lot.position_id, price: c.lines[0].price };
              return { p: fireRaise(), send: () => raiseSend };
            });
          }
        }
      for (const step of steps) {
        const { p, send } = step();
        if (!p) break;
        await p;
        if (send()?.refused) break;
      }
    } finally {
      batching = false;
      orderDraft.raise = null;
      orderDraft.tpMove = null;
    }
  }

  /** 위험 R 칩(서버 `sizing.qty_at_r`) — 차수마다 수량이 같은 차수 수면 그대로, 아니면 합계를 지금 비율로. */
  function applyR(q: { total_qty: string | null; legs_qty: string[] }): void {
    if (q.legs_qty.length === orderDraft.legs.length) {
      orderDraft.legs = orderDraft.legs.map((l, i) => ({ ...l, qty: trimDecimal(q.legs_qty[i]) }));
    } else if (q.total_qty !== null) {
      orderDraft.legs = scaleTotal(orderDraft.legs, Number(trimDecimal(q.total_qty)));
    }
  }

  // ── 머리 · 눈금 · 위험 상자 — 서버 값만 ──
  const fmt = (p: number) => decimalText(trimDecimal(String(p)));
  /** 보유 손절 줄의 이름 — 서버 줄 상태(손절 · 본절, 바뀌지 않은 줄만), 새로 더한 줄은 손절. */
  function stopName(i: number, n: number): string {
    const base = orderDraft.base?.stops[i];
    const row = orderDraft.stops[i];
    const server = lotLinesNow?.stop_lines[i] ?? null;
    const word = server?.state === 'BREAKEVEN' && base && row && priceOf(base.price) === priceOf(row.price) ? '본절' : '손절';
    return `${word}${n > 1 ? i + 1 : ''}`;
  }
  /** 바뀌지 않은 보유 줄의 손익(서버 `pnl_at_line` · 시드 대비) — 바꾼 줄은 서버가 다시 셀 때까지 없음. */
  function lineNote(kind: 'stop' | 'tp', i: number): string | null {
    const base = kind === 'stop' ? orderDraft.base?.stops[i] : orderDraft.base?.tps[i];
    const row = kind === 'stop' ? orderDraft.stops[i] : orderDraft.tps[i];
    if (!base || !row || priceOf(base.price) !== priceOf(row.price) || qtyOf(base.qty) !== qtyOf(row.qty)) return null;
    const server = kind === 'stop' ? lotLinesNow?.stop_lines[i] : lotLinesNow?.tp_lines.filter((t) => t.status !== 'FILLED')[i];
    if (!server?.pnl_at_line) return null;
    const v = trimDecimal(server.pnl_at_line);
    return `${v.startsWith('-') ? '−' : '+'}${money(v.replace(/^-/, ''))}${server.pnl_at_line_nav_bp !== null ? ` · 시드 ${pct2(server.pnl_at_line_nav_bp)}` : ''}`;
  }
  const marks = $derived.by((): Mark[] => {
    const out: Mark[] = [];
    const add = (key: string, text: string, label: string, tone: Mark['tone'], side: Mark['side'], small = false) => {
      const p = priceOf(text);
      if (p !== null) out.push({ key, price: p, label, tone, side, small });
    };
    if (orderDraft.tab === 'buy') {
      orderDraft.legs.forEach((l, i) => add(`leg:${i}`, l.price, `${i + 1}차`, 'leg', 'down'));
      if (!lots.length) {
        orderDraft.entryStops.forEach((l, i) => add(`estop:${i}`, l.price, `손절${orderDraft.entryStops.length > 1 ? i + 1 : ''}`, 'stop', 'down'));
        if (orderDraft.buyInval !== null) add('inval', orderDraft.buyInval, '무효', 'inval', 'up');
        orderDraft.entryTps.forEach((l, i) => add(`etp:${i}`, l.price, `익절${orderDraft.entryTps.length > 1 ? i + 1 : ''}`, 'tp', 'up'));
      }
    } else {
      orderDraft.stops.forEach((l, i) => add(`stop:${i}`, l.price, stopName(i, orderDraft.stops.length), stopName(i, orderDraft.stops.length).startsWith('본절') ? 'breakeven' : 'stop', 'down'));
      if (orderDraft.sellInval !== null) add('inval', orderDraft.sellInval, '무효', 'inval', 'down');
      orderDraft.tps.forEach((l, i) => add(`tp:${i}`, l.price, `익절${orderDraft.tps.length > 1 ? i + 1 : ''}`, 'tp', 'up'));
    }
    if (quote?.ask) add('ask', quote.ask, '매도1', 'quote', 'up', true);
    if (quote?.bid) add('bid', quote.bid, '매수1', 'quote', 'down', true);
    return out;
  });
  const nowPx = $derived(quote?.price ? priceOf(quote.price) : null);
  const avgPx = $derived(lot ? priceOf(lot.avg_price) : null);
  const pct2 = (bp: number | null) => (bp === null ? '—' : `${bp > 0 ? '+' : bp < 0 ? '−' : ''}${(Math.abs(bp) / 100).toFixed(2)} %`);
  /**
   * 손절 나가면 · 익절 나가면(₩ · 시드 대비) — 매수 탭 = 미리보기 `risk.lines.exit_all`(그 전 서버의 한 차수면 `risk`), 매도 탭 = 로트 줄의
   * `exit_all`(서버). 없으면 그 까닭.
   */
  const exitFig = $derived.by((): { stops: { pnl: string | null; nav_bp: number | null; r: string | null } | null; tps: { pnl: string | null; nav_bp: number | null } | null; why: string } => {
    if (orderDraft.tab === 'buy') {
      const lines = pv?.risk?.lines?.exit_all ?? null;
      if (lines) return { stops: lines.stops ? { pnl: lines.stops.pnl, nav_bp: lines.stops.nav_bp, r: lines.stops.r_bp !== null ? rText(lines.stops.r_bp) : null } : null, tps: lines.tps, why: '' };
      const rk = pv?.risk ?? null;
      if (rk && simple) return { stops: { pnl: rk.loss_at_stop ? `-${rk.loss_at_stop}` : null, nav_bp: rk.loss_at_stop_nav_bp !== null ? -rk.loss_at_stop_nav_bp : null, r: rk.loss_at_stop_r ? `${rk.loss_at_stop_r}R` : null }, tps: null, why: '익절 나가면 — 이 서버 미리보기에 줄 손익(risk.lines) 없음' };
      return { stops: null, tps: null, why: pv ? reasonText(pv.risk_blank_reason) : '미리보기 받는 중' };
    }
    const ex = lotLinesNow?.exit_all ?? null;
    if (ex) return { stops: ex.stops ? { pnl: ex.stops.pnl, nav_bp: ex.stops.nav_bp, r: ex.stops.r_bp !== null ? rText(ex.stops.r_bp) : null } : null, tps: ex.tps, why: '' };
    return { stops: null, tps: null, why: lotLinesNow ? reasonText(lotLinesNow.exit_all_blank_reason) : (lotLinesWhy ?? '로트 줄(lines)을 이 서버가 아직 내지 않음') };
  });
  const signedMoney = (v: string | null) => (v === null ? '—' : `${v.trim().startsWith('-') ? '−' : '+'}${money(trimDecimal(v.trim().replace(/^-/, '')))}`);
  /** 보유 손절 블록 머리의 본절가(서버) — 수량 경고가 없을 때만. */
  const breakeven = $derived(lotLinesNow?.breakeven_price ? decimalText(trimDecimal(lotLinesNow.breakeven_price)) : null);
</script>

{#snippet handle(label: string)}
  <button type="button" class="handle" aria-label="{label} — 끌거나 화살표 키로 옮김" onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up} onkeydown={nudge}>
    <svg width="10" height="16" viewBox="0 0 10 16" fill="currentColor" aria-hidden="true"><circle cx="2.5" cy="3" r="1.4" /><circle cx="7.5" cy="3" r="1.4" /><circle cx="2.5" cy="8" r="1.4" /><circle cx="7.5" cy="8" r="1.4" /><circle cx="2.5" cy="13" r="1.4" /><circle cx="7.5" cy="13" r="1.4" /></svg>
  </button>
{/snippet}

<svelte:window bind:innerWidth={viewW} bind:innerHeight={viewH} />

{#if docked}
  {#if !orderDraft.open}
    <div class="dock" style={where} bind:this={box} bind:offsetWidth={boxW} bind:offsetHeight={boxH} role="group" aria-label="주문 상자 — {title}">
      {@render handle('주문 상자 옮기기')}
      <button type="button" class="open" aria-expanded="false" onclick={() => orderDraft.openFor(market, symbol, prefill)}>
        <b class="word">주문</b>
        <span class="nm">{title}</span>
        <span class="held" use:tip={heldLine.why}>{heldLine.text}{#if openOrders.length} · 미체결 {openOrders.length}{/if}</span>
        <svg class="chev" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 15l6-6 6 6" /></svg>
      </button>
    </div>
    <!-- 폰: 접힌 상자가 탭 바 위에 떠 있어 본문 맨 아래 줄을 덮던 것 — 그만큼 본문 끝에 빈 자리(데스크 폭은 그리지 않음). -->
    <div class="dock-room" aria-hidden="true"></div>
  {:else}
    <section class="ticket" class:live={acct?.lane === 'LIVE'} class:full={sheetFull} style={where} bind:this={box} bind:offsetWidth={boxW} bind:offsetHeight={boxH} aria-label="주문 창 — {title}">
      <button type="button" class="grip" aria-label={sheetFull ? '시트 줄이기 — 아래로 끌면 접힘' : '시트 전체로 — 위로 끌면 전체, 아래로 끌면 접힘'} onpointerdown={sheetDown} onpointerup={sheetUp} onpointercancel={() => (sheetGrab = null)} onclick={sheetTap}><i></i></button>
      <header>
        {@render handle('주문 창 옮기기')}
        <b class="word">주문</b>
        <span class="nm">{title} <span class="code tnum">{symbol}</span></span>
        <button type="button" class="fold" aria-label="주문 창 접기" aria-expanded="true" onclick={() => orderDraft.setOpen(false)}>
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
        </button>
      </header>
      <div class="body lt">
        <!-- 줄 기반 주문 창(정민님 10-19 확정) — 계좌 · 현황(이름 · 가격 · 보유 · 눈금 · 걸린 주문 · 손절/익절 나가면) · 매수/매도 탭. 설명 문장 없음. -->
        <div class="acct" role="group" aria-label="계좌">
          {#each accounts as a (a.account_id)}
            {@const off = a.lane === 'LIVE' && !(liveModel?.data.accounts.find((l) => l.account_id === a.account_id)?.approval === 'ON')}
            <button type="button" aria-pressed={acct?.account_id === a.account_id} disabled={off} use:tip={off ? `실거래 꺼짐 — 자동매매에서 켬 · ${a.account_id}` : `${a.account_id} · ${VENUE_WORD[a.venue]}`} onclick={() => (orderDraft.account = a.account_id)}>
              {LANE_LABEL[a.lane] ?? a.lane}{off ? ' 꺼짐' : ''}
            </button>
          {:else}
            <span class="note" class:warn={!cmd && cmdFail !== null}>{cmd ? reasonText(cmd.order_accounts_blank_reason) : (cmdFail ?? '계좌 읽는 중')}</span>
          {/each}
        </div>

        <section class="now" aria-label="현황">
          <p class="nm">
            <b>{title}</b>
            <span class="px tnum">{quote?.price ? decimalText(trimDecimal(quote.price)) : '—'}</span>
            {#if change !== null}<span class="chg tnum" class:up={change > 0} class:down={change < 0}>{change > 0 ? '+' : change < 0 ? '−' : ''}{Math.abs(change).toFixed(2)} %</span>{/if}
          </p>
          <p class="hold tnum">
            {#if lot}
              {#if lots.length > 1}
                <select bind:value={orderDraft.sellLot} aria-label="보유 로트">{#each lots as l (l.position_id)}<option value={l.position_id}>{l.qty}주 · {l.avg_price}</option>{/each}</select>
              {/if}
              보유 {decimalText(trimDecimal(lot.qty))}주 · 평단 {decimalText(trimDecimal(lot.avg_price))}
              {#if lot.valuation?.unrealized_net}
                <span class:up={(lot.valuation.unrealized_net_bp_of_cost ?? 0) > 0} class:down={(lot.valuation.unrealized_net_bp_of_cost ?? 0) < 0} use:tip={lot.valuation.blank_reason}>· {decimalText(trimDecimal(lot.valuation.unrealized_net))} ({pct2(lot.valuation.unrealized_net_bp_of_cost)})</span>
              {/if}
              {#if slotFail}<span class="warn" use:tip={refusalText(slotFail)}>· 매도 자리 못 읽음</span>{/if}
            {:else if book}
              보유 없음
            {:else}
              <span class="note" class:warn={bookFail !== null}>{bookFail ? `장부 못 읽음 — ${refusalText(bookFail)}` : '장부 읽는 중'}</span>
            {/if}
          </p>
          <PriceRuler {marks} now={nowPx} avg={avgPx} {fmt} />
          <dl class="figs tnum">
            <dt>걸린 주문</dt>
            <dd>
              {working.length ? `${working.length}건` : book ? '없음' : '—'}{#if lotWaiting.person}<span class="note"> · 차수 {lotWaiting.person}개 대기{lotWaiting.carried ? ` (이월 ${lotWaiting.carried})` : ''}</span>{/if}{#if lotWaiting.system}<span class="note"> · 시스템 {lotWaiting.system}</span>{/if}
            </dd>
            <dt>손절 나가면</dt>
            <dd>
              {#if exitFig.stops}
                <span class:down={(exitFig.stops.pnl ?? '').trim().startsWith('-')} class:up={!!exitFig.stops.pnl && !exitFig.stops.pnl.trim().startsWith('-')}>{signedMoney(exitFig.stops.pnl)} · 시드 {pct2(exitFig.stops.nav_bp)}{exitFig.stops.r ? ` · ${exitFig.stops.r}` : ''}</span>
              {:else}
                <span class="note" use:tip={exitFig.why}>—</span>
              {/if}
            </dd>
            <dt>익절 나가면</dt>
            <dd>
              {#if exitFig.tps}
                <span class="up">{signedMoney(exitFig.tps.pnl)} · 시드 {pct2(exitFig.tps.nav_bp)}</span>
              {:else if (orderDraft.tab === 'buy' ? orderDraft.entryTps : orderDraft.tps).length}
                <span class="note" use:tip={exitFig.why}>—</span>
              {:else}
                <span class="note">익절선 없음</span>
              {/if}
            </dd>
          </dl>
        </section>

        <!-- 걸린 주문과 취소 · 정정은 상자 위쪽(정민님 10-19 "주문 넣고 취소가 없음" — 맨 아래에 묻혀 있었다). 없으면 한 줄. -->
        <WorkingOrders orders={working} {acct} {liveOn} {market} {symbol} band={pv?.band ?? null} loaded={book !== null} />

        <div class="tabs" role="tablist" aria-label="매수 매도">
          <button type="button" role="tab" class="buy" aria-selected={orderDraft.tab === 'buy'} onclick={() => orderDraft.pickTab('buy')}>매수</button>
          <button type="button" role="tab" class="sell" aria-selected={orderDraft.tab === 'sell'} onclick={() => orderDraft.pickTab('sell')}>매도</button>
        </div>

        {#if orderDraft.tab === 'buy'}
          <div class="blk">
            <p class="bh"><span class="lab">{lots.length ? '추가 매수' : '매수 차수'}</span></p>
            {#each orderDraft.legs as l, i (i)}
              <LineRow
                label={`${i + 1}차`}
                tone="buy"
                price={l.price}
                qty={l.qty}
                onprice={(v) => (orderDraft.legs = orderDraft.legs.map((x, k) => (k === i ? { ...x, price: v } : x)))}
                onqty={(v) => (orderDraft.legs = orderDraft.legs.map((x, k) => (k === i ? { ...x, qty: v } : x)))}
                onstep={stepper(() => orderDraft.legs[i]?.price ?? '', (v) => (orderDraft.legs = orderDraft.legs.map((x, k) => (k === i ? { ...x, price: v } : x))))}
                stepWhy={tickWhy}
                ondel={orderDraft.legs.length > 1 ? () => (orderDraft.legs = removeLine(orderDraft.legs, i, 1)) : null}
              />
            {/each}
            <div class="chips">
              <button type="button" class="add" disabled={orderDraft.legs.length >= MAX_LEGS} onclick={() => (orderDraft.legs = addLine(orderDraft.legs, MAX_LEGS, (last) => ({ price: last?.price ?? '', qty: last?.qty ?? '' })))}>+ 차수</button>
              <span class="note">추천</span>
              <button type="button" class="chip" onclick={() => (orderDraft.legs = applyRatio(orderDraft.legs, '1:1:1'))}>1:1:1</button>
              <button type="button" class="chip" onclick={() => (orderDraft.legs = applyRatio(orderDraft.legs, '1:2:2'))}>1:2:2</button>
            </div>
            <p class="note tnum">
              합계 {legTotal}주{#if orderDraft.legs.length === 1 && szNow?.cash_needed} · {money(szNow.cash_needed)}{#if szNow.pct_bp_effective !== null} · 가용 현금 {bpText(szNow.pct_bp_effective)}{/if}{/if}
            </p>
            <div class="chips">
              <span class="note">합계를</span>
              {#each [1000, 2500, 5000] as bp (bp)}
                {@const s = steps.find((x) => x.pct_bp === bp) ?? null}
                <button type="button" class="chip" disabled={!s || s.qty === null} use:tip={s && s.qty === null ? reasonText(s.qty_blank_reason) : !s ? '미리보기 대기' : null} onclick={() => s?.qty && (orderDraft.legs = scaleTotal(orderDraft.legs, Number(s.qty)))}>현금 {bp / 100}%</button>
              {/each}
              {#each [5000, 10000] as rb (rb)}
                {@const q = sz?.qty_at_r.find((x) => x.r_bp === rb) ?? null}
                <button type="button" class="chip" disabled={!q || q.total_qty === null} use:tip={!q ? '위험 R 합계 — 서버 미리보기에 없음' : q.total_qty === null ? q.blank_reason : null} onclick={() => q && applyR(q)}>위험 {rb / 10000}R</button>
              {/each}
            </div>
          </div>

          {#if !lots.length}
            <div class="seg" role="group" aria-label="관리">
              <span class="note">관리</span>
              {#each PLAYBOOK_CHOICES as c (c.value)}
                <button type="button" aria-pressed={orderDraft.playbook === c.value} use:tip={c.line} onclick={() => (orderDraft.playbook = c.value)}>{PLAYBOOK_SHORT[c.value] ?? c.value}</button>
              {/each}
            </div>

            <div class="blk">
              <p class="bh"><span class="lab stop">손절</span>{#if entryStopWarn(orderDraft.legs, orderDraft.entryStops)}<span class="warn">{entryStopWarn(orderDraft.legs, orderDraft.entryStops)}</span>{/if}</p>
              {#each orderDraft.entryStops as l, i (i)}
                <LineRow
                  label={`손절${orderDraft.entryStops.length > 1 ? i + 1 : ''}`}
                  tone="stop"
                  price={l.price}
                  qty={l.qty}
                  onprice={(v) => (orderDraft.entryStops = orderDraft.entryStops.map((x, k) => (k === i ? { ...x, price: v } : x)))}
                  onqty={(v) => (orderDraft.entryStops = orderDraft.entryStops.map((x, k) => (k === i ? { ...x, qty: v } : x)))}
                  onstep={stepper(() => orderDraft.entryStops[i]?.price ?? '', (v) => (orderDraft.entryStops = orderDraft.entryStops.map((x, k) => (k === i ? { ...x, price: v } : x))))}
                  stepWhy={tickWhy}
                  ondel={orderDraft.entryStops.length > 1 ? () => (orderDraft.entryStops = removeLine(orderDraft.entryStops, i, 1)) : null}
                />
              {/each}
              <div class="chips"><button type="button" class="add" disabled={orderDraft.entryStops.length >= MAX_STOPS} onclick={() => (orderDraft.entryStops = addLine(orderDraft.entryStops, MAX_STOPS, (last) => ({ price: last?.price ?? '', qty: String(Math.max(0, legTotal - totalQty(orderDraft.entryStops))) })))}>+ 손절</button></div>
            </div>

            <div class="blk">
              <p class="bh"><span class="lab inval">무효(종가)</span>{#if invalWarn(orderDraft.buyInval, orderDraft.legs)}<span class="warn">{invalWarn(orderDraft.buyInval, orderDraft.legs)}</span>{/if}</p>
              {#if orderDraft.buyInval !== null}
                <LineRow label="전량" tone="inval" price={orderDraft.buyInval} qty={String(legTotal)} qtyReadonly onprice={(v) => (orderDraft.buyInval = v)} onstep={stepper(() => orderDraft.buyInval ?? '', (v) => (orderDraft.buyInval = v))} stepWhy={tickWhy} ondel={() => (orderDraft.buyInval = null)} />
              {:else}
                <div class="chips"><button type="button" class="add" onclick={() => (orderDraft.buyInval = orderDraft.entryStops[0]?.price ?? '')}>+ 무효선</button></div>
              {/if}
            </div>

            <div class="blk">
              <p class="bh"><span class="lab tp">익절</span>{#if tpWarn(orderDraft.entryTps, legTotal, '매수')}<span class="warn">{tpWarn(orderDraft.entryTps, legTotal, '매수')}</span>{/if}</p>
              {#each orderDraft.entryTps as l, i (i)}
                <LineRow
                  label={`익절${orderDraft.entryTps.length > 1 ? i + 1 : ''}`}
                  tone="tp"
                  price={l.price}
                  qty={l.qty}
                  onprice={(v) => (orderDraft.entryTps = orderDraft.entryTps.map((x, k) => (k === i ? { ...x, price: v } : x)))}
                  onqty={(v) => (orderDraft.entryTps = orderDraft.entryTps.map((x, k) => (k === i ? { ...x, qty: v } : x)))}
                  onstep={stepper(() => orderDraft.entryTps[i]?.price ?? '', (v) => (orderDraft.entryTps = orderDraft.entryTps.map((x, k) => (k === i ? { ...x, price: v } : x))))}
                  stepWhy={tickWhy}
                  ondel={() => (orderDraft.entryTps = removeLine(orderDraft.entryTps, i))}
                />
              {/each}
              <div class="chips"><button type="button" class="add" disabled={orderDraft.entryTps.length >= MAX_TPS} onclick={() => (orderDraft.entryTps = addLine(orderDraft.entryTps, MAX_TPS, (last) => ({ price: last?.price ?? '', qty: String(Math.max(0, legTotal - totalQty(orderDraft.entryTps))) })))}>+ 익절</button></div>
            </div>
          {/if}

          {#if pv?.door?.verdict === 'REFUSED'}<p class="why" class:stale={!fresh} use:tip={pv.door.detail ?? null}>{pv.door.text}</p>{/if}
        {:else if !lots.length}
          <p class="note">{book ? '보유 없음' : '장부 읽는 중'}</p>
        {:else}
          <div class="blk">
            <p class="bh"><span class="lab">지금 팔기</span><span class="note tnum">{lotQty}주</span></p>
            <LineRow
              label="가격"
              tone="plain"
              price={orderDraft.sellNow.price}
              qty={orderDraft.sellNow.qty}
              onprice={(v) => (orderDraft.sellNow = { ...orderDraft.sellNow, price: v })}
              onqty={(v) => (orderDraft.sellNow = { ...orderDraft.sellNow, qty: v })}
              onstep={stepper(() => orderDraft.sellNow.price, (v) => (orderDraft.sellNow = { ...orderDraft.sellNow, price: v }))}
              stepWhy={tickWhy}
              ondel={(qtyOf(orderDraft.sellNow.qty) ?? 0) > 0 ? () => (orderDraft.sellNow = { ...orderDraft.sellNow, qty: '' }) : null}
            />
            <div class="chips">
              {#each [25, 50, 100] as pct (pct)}
                <button type="button" class="chip" onclick={() => (orderDraft.sellNow = { ...orderDraft.sellNow, qty: String(pctQty(lotQty, pct)) })}>{pct}%</button>
              {/each}
              {#if (qtyOf(orderDraft.sellNow.qty) ?? 0) > 0 && szNow?.notional}<span class="note tnum push">{money(szNow.notional)}</span>{/if}
            </div>
          </div>

          <div class="blk sep">
            <p class="bh"><span class="lab tp">익절</span>{#if orderDraft.relaidShown('tps')}<span class="warn">서버 줄 바뀜</span>{:else if tpWarn(orderDraft.tps, lineQty, lineWord) ?? tpNearWhy}<span class="warn">{tpWarn(orderDraft.tps, lineQty, lineWord) ?? tpNearWhy}</span>{/if}</p>
            {#each orderDraft.tps as l, i (i)}
              <LineRow
                label={`익절${orderDraft.tps.length > 1 ? i + 1 : ''}`}
                tone="tp"
                price={l.price}
                qty={l.qty}
                onprice={(v) => (orderDraft.tps = orderDraft.tps.map((x, k) => (k === i ? { ...x, price: v } : x)))}
                onqty={(v) => (orderDraft.tps = orderDraft.tps.map((x, k) => (k === i ? { ...x, qty: v } : x)))}
                onstep={stepper(() => orderDraft.tps[i]?.price ?? '', (v) => (orderDraft.tps = orderDraft.tps.map((x, k) => (k === i ? { ...x, price: v } : x))))}
                note={lineNote('tp', i)}
                stepWhy={tickWhy}
                ondel={() => (orderDraft.tps = removeLine(orderDraft.tps, i))}
              />
            {/each}
            <div class="chips"><button type="button" class="add" disabled={orderDraft.tps.length >= MAX_TPS} onclick={() => (orderDraft.tps = addLine(orderDraft.tps, MAX_TPS, (last) => ({ price: last?.price ?? quote?.ask ?? '', qty: String(Math.max(0, lineQty - totalQty(orderDraft.tps))) })))}>+ 익절</button></div>
          </div>

          <div class="blk sep">
            <p class="bh"><span class="lab stop">손절 · 본절</span>{#if lotLinesWhy}<span class="warn" use:tip={lotLinesWhy}>줄 못 읽음</span>{:else if orderDraft.relaidShown('stops')}<span class="warn">서버 줄 바뀜</span>{:else if stopWarn(orderDraft.stops, lineQty, lineWord)}<span class="warn">{stopWarn(orderDraft.stops, lineQty, lineWord)}</span>{:else if breakeven}<span class="note tnum">본절가 {breakeven}</span>{/if}</p>
            {#each orderDraft.stops as l, i (i)}
              <LineRow
                label={stopName(i, orderDraft.stops.length)}
                tone="stop"
                price={l.price}
                qty={l.qty}
                onprice={(v) => (orderDraft.stops = orderDraft.stops.map((x, k) => (k === i ? raiseOnly(x, v) : x)))}
                onqty={(v) => (orderDraft.stops = orderDraft.stops.map((x, k) => (k === i ? { ...x, qty: v } : x)))}
                onstep={stepper(() => orderDraft.stops[i]?.price ?? '', (v) => (orderDraft.stops = orderDraft.stops.map((x, k) => (k === i ? raiseOnly(x, v) : x))))}
                note={lineNote('stop', i)}
                stepWhy={tickWhy}
                downOff={atFloor(l)}
                ondel={orderDraft.stops.length > 1 ? () => (orderDraft.stops = removeLine(orderDraft.stops, i, 1)) : null}
              />
            {/each}
            <div class="chips"><button type="button" class="add" disabled={orderDraft.stops.length >= MAX_STOPS} onclick={() => (orderDraft.stops = addLine(orderDraft.stops, MAX_STOPS, (last) => ({ price: last?.price ?? '', qty: String(Math.max(0, lineQty - totalQty(orderDraft.stops))), floor: null })))}>+ 손절</button></div>
          </div>

          <div class="blk sep">
            <p class="bh"><span class="lab inval">무효(종가)</span>{#if orderDraft.relaidShown('inval')}<span class="warn">서버 줄 바뀜</span>{/if}</p>
            {#if orderDraft.sellInval !== null}
              <LineRow label="전량" tone="inval" price={orderDraft.sellInval} qty={String(lotQty)} qtyReadonly onprice={(v) => (orderDraft.sellInval = v)} onstep={stepper(() => orderDraft.sellInval ?? '', (v) => (orderDraft.sellInval = v))} stepWhy={tickWhy} ondel={() => (orderDraft.sellInval = null)} />
            {:else}
              <div class="chips"><button type="button" class="add" onclick={() => (orderDraft.sellInval = orderDraft.stops[0]?.price ?? '')}>+ 무효선</button></div>
            {/if}
          </div>
        {/if}

        <!-- 확인 단계 — 서버 판정 그대로(호가 거리 · 금액). -->
        {#if (orderDraft.tab === 'buy' || sellList.some((c) => c.group === 'sellNow')) && devNeeded}
          <label class="check warn"><input type="checkbox" bind:checked={devOk} /> 지정가 확인{szNow?.deviation ? ` — ${deviationText(szNow.deviation)}` : ''}</label>
        {/if}
        {#if (orderDraft.tab === 'buy' || sellList.some((c) => c.group === 'sellNow')) && amountConfirmNeeded}
          <label class="check warn"><input type="checkbox" bind:checked={amountOk} /> 금액 확인 — {amountLine}</label>
        {/if}
        {#if failNow}<p class="why">미리보기 거부 — {refusalText(failNow)}</p>{/if}

        {#if orderDraft.tab === 'buy'}
          {#if acct?.lane === 'LIVE' && liveOn && !buyWarn}
            {#key slideGen}
              <SlideConfirm label={`실거래 ${verb}${orderDraft.legs.length > 1 ? ` ${orderDraft.legs.length}차` : ''} ${legTotal}주 · ${acct.account_id}`} enabled={gate.ok || !!pending?.fired} server={pending?.server ?? null} onfire={() => void fire()} />
            {/key}
            <p class="why warn">실제 돈 — 밀면 토스로 바로 나간다</p>
          {:else}
            <button type="button" class="submit buy" aria-disabled={!!buyWarn || !gate.ok} use:tip={buyWarn ?? gate.why} onclick={() => !buyWarn && void fire()}>
              {acct ? `${LANE_LABEL[acct.lane] ?? acct.lane} ` : ''}{verb}{orderDraft.legs.length > 1 ? ` ${orderDraft.legs.length}차` : ''} {legTotal}주 보내기
            </button>
          {/if}
          {#if buyWarn}<p class="why">{buyWarn}</p>{:else if gate.why}<p class="why">{gate.why}</p>{/if}
        {:else if lots.length}
          {#if acct?.lane === 'LIVE' && liveOn && sellList.length && !sellPending}
            {#key slideGen}
              <SlideConfirm label={`실거래 보내기 · ${sellList.length}건 · ${acct.account_id}`} enabled={!batching} server={pending?.server ?? null} onfire={() => void sendSell()} />
            {/key}
            <p class="why warn">실제 돈 — 밀면 토스로 바로 나간다</p>
          {:else}
            <button type="button" class="submit sell" aria-disabled={!sellList.length || !!sellPending || batching} use:tip={sellPending} onclick={() => void sendSell()}>
              {sellList.length ? `${acct ? `${LANE_LABEL[acct.lane] ?? acct.lane} ` : ''}보내기 · ${sellList.length}건` : '바꾼 것 없음'}
            </button>
          {/if}
          {#if sellPending}<p class="why">{sellPending}</p>{:else if sellList.some((c) => c.group === 'sellNow') && gate.why}<p class="why">{gate.why}</p>{/if}
        {/if}

        {#each sends as s (s.send.commandId)}
          <div class="rcpt">
            <p class="dim">{s.label}</p>
            {#if s.send.refused}<p class="why">보내지 않음 — {refusalText(s.send.refused)}</p>{/if}
            {#if s.send.unknown}<p class="why">결과 미확정 — 영수증 확인 {s.send.unknown === 'checking' ? '중' : '불가'}</p>{/if}
            {#if s.send.receipt}
              <CommandReceipt receipt={s.send.receipt} note={s.note} />
              {#if s.send.receipt.sized}<p class="sub">{sizedText(s.send.receipt.sized)}</p>{/if}
            {/if}
          </div>
        {/each}
        {#each [linesSend, raiseSend, tpSend] as s, i (i)}
          {#if s}
            <div class="rcpt">
              <p class="dim">{i === 0 ? '줄 바꾸기' : i === 1 ? '손절 올림' : '익절선'}</p>
              {#if s.refused}<p class="why">보내지 않음 — {refusalText(s.refused)}</p>{/if}
              {#if s.unknown}<p class="why">결과 미확정 — 영수증 확인 {s.unknown === 'checking' ? '중' : '불가'}</p>{/if}
              {#if s.receipt}<CommandReceipt receipt={s.receipt} />{/if}
            </div>
          {/if}
        {/each}

        <details class="more">
          <summary>수수료 · 증권사 · 체결 조건</summary>
          <label class="fld">
            체결 조건
            <select bind:value={orderDraft.tif}>
              {#each tifs as t (t)}<option value={t}>{TIF_WORD[t]}</option>{/each}
            </select>
          </label>
          {#if pv}
            <p class="pr"><span>수수료 · 세금</span><b>{pv.fee ? moneyText(trimDecimal(pv.fee.amount), pv.fee.currency) : reasonText(pv.fee_blank_reason)}</b></p>
            <p class="pr"><span>증권사 주문가능</span><b>{pv.broker_cash?.orderable_cash ? moneyText(pv.broker_cash.orderable_cash, pv.broker_cash.currency) : reasonText(pv.broker_cash_blank_reason)}</b></p>
            {#if pv.lane === 'LIVE' && pv.broker_limits}
              {@const bl = pv.broker_limits}
              <p class="pr"><span>증권사 판매가능</span><b>{bl.sellable_quantity !== null ? `${bl.sellable_quantity}주` : reasonText(bl.sellable_quantity_blank_reason)}</b></p>
              <p class="pr"><span>증권사 상하한가</span><b>{bl.price_limit ? `${bl.price_limit.lower ?? '—'} ~ ${bl.price_limit.upper ?? '—'}` : reasonText(bl.price_limit_blank_reason)}</b></p>
              <p class="pr"><span>증권사 수수료율</span><b>{bl.commission_rate !== null ? rateText(bl.commission_rate) : reasonText(bl.commission_rate_blank_reason)}</b></p>
            {/if}
            {#if pv.band}<p class="pr"><span>오늘 제한폭</span><b>{decimalText(pv.band.lower)} ~ {decimalText(pv.band.upper)}</b></p>{/if}
          {/if}
          {#if book?.data.account}
            <p class="pr"><span>장부 현금 · 예약</span><b>{moneyText(book.data.account.cash, book.data.account.currency)} · {moneyText(book.data.account.reserved, book.data.account.currency)}</b></p>
          {/if}
          {#if restingSellNote(acct?.lane ?? null, orderDraft)}<p class="sub warn">{RESTING_SELL_NOTE}</p>{/if}
        </details>
      </div>
    </section>
  {/if}
{/if}

<style>
  .ticket,
  .dock {
    position: fixed;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: 12px;
  }

  /* 펼친 주문 창 — 머리는 그대로, 본문만 굴린다. */
  .ticket {
    z-index: var(--z-popover, 40);
    display: flex;
    flex-direction: column;
    width: 380px;
    max-width: calc(100vw - 32px);
    max-height: calc(100vh - 32px);
    overflow: hidden;
    box-shadow: 0 16px 48px rgb(0 0 0 / 0.18), 0 2px 8px rgb(0 0 0 / 0.08);
    font-size: var(--fs-12);
  }

  /* 접힌 상자 — 탭 바 · 머리 위, 서랍 · 모달 아래(그것들이 열리면 덮인다). */
  .dock {
    z-index: calc(var(--z-tabbar) + 1);
    display: flex;
    align-items: center;
    gap: 2px;
    max-width: calc(100vw - 32px);
    padding: 4px 6px 4px 2px;
    box-shadow: 0 8px 28px rgb(0 0 0 / 0.16), 0 1px 4px rgb(0 0 0 / 0.08);
  }

  .handle {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 44px;
    border: 0;
    background: transparent;
    color: var(--ink3);
    cursor: grab;
    touch-action: none;
  }

  .handle:active {
    cursor: grabbing;
  }

  .open {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    min-height: 44px;
    padding: 0 6px;
    border: 0;
    background: transparent;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    cursor: pointer;
    white-space: nowrap;
  }

  .word {
    flex: none;
    font-size: var(--fs-15);
    font-weight: 700;
    color: var(--ink);
  }

  /* 이름은 줄여 겹치지 않는다(정민님 10-19) — 가장 긴 낱말 폭 아래로는 줄지 않고(min-width auto), 넘치면 낱말 사이에서 줄바꿈. 말줄임 없음. 펼친 창 머리의 `.nm`(한 줄 flex · nowrap)이 여기까지 오지 않게 `.dock` 으로 좁힌다. */
  .dock .nm {
    display: block;
    flex: 0 1 auto;
    gap: 0;
    white-space: normal;
    word-break: keep-all;
    overflow-wrap: break-word;
    line-height: 1.3;
    color: var(--ink2);
  }

  .code {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .held {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .chev {
    flex: none;
    color: var(--ink3);
  }

  .fold {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    margin-left: auto;
    border: 0;
    background: transparent;
    color: var(--ink3);
    cursor: pointer;
    border-radius: 6px;
  }

  .handle:focus-visible,
  .open:focus-visible,
  .fold:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
    border-radius: 6px;
  }

  /* 실거래 = 주의색 선 하나(상자 아님 — 명세 D7). */
  .ticket.live header {
    box-shadow: inset 0 2px 0 var(--warn);
  }

  header {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 2px 4px 2px 2px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  header .handle {
    height: 40px;
  }

  .grip {
    display: none;
  }

  .dock-room {
    display: none;
  }

  .body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    display: grid;
    align-content: start;
    gap: 7px;
    padding: 9px 10px 10px;
    min-width: 0;
  }

  /* 줄 기반 주문 창(정민님 10-19 시안) — 계좌 칸 · 현황 · 탭 · 블록(머리 = 이름 + 짧은 경고) · 같은 모양의 줄. */
  .body.lt {
    gap: 12px;
    padding: 10px 14px 14px;
    font-size: var(--fs-13);
  }

  .acct {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    gap: 2px;
    padding: 2px;
    background: var(--s2);
    border-radius: 8px;
  }

  .acct button {
    height: 32px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
    cursor: pointer;
  }

  .acct button[aria-pressed='true'] {
    background: var(--s1);
    color: var(--ink);
    font-weight: 600;
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.08);
  }

  .acct button:disabled {
    color: var(--ink3);
    cursor: not-allowed;
  }

  .now {
    display: grid;
    gap: 4px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  .nm {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin: 0;
    white-space: nowrap;
  }

  .nm b {
    font-size: var(--fs-16);
    font-weight: 700;
    color: var(--ink);
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .nm .px {
    font-family: var(--f-mono);
    font-size: 17px;
    font-weight: 600;
    color: var(--ink);
  }

  .chg {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .hold {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink2);
  }

  .hold select {
    font: inherit;
    font-size: var(--fs-12);
    margin-right: 6px;
  }

  .figs {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 1px 10px;
    margin: 0;
    font-size: var(--fs-12);
  }

  .figs dt {
    color: var(--ink3);
  }

  .figs dd {
    margin: 0;
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    margin: 0 -14px;
  }

  .tabs button {
    height: 44px;
    border: 0;
    background: transparent;
    font: inherit;
    font-size: var(--fs-15);
    font-weight: 700;
    color: var(--ink3);
    box-shadow: inset 0 -1px 0 var(--line);
    cursor: pointer;
  }

  .tabs .buy[aria-selected='true'] {
    color: var(--up);
    box-shadow: inset 0 -3px 0 var(--up);
  }

  .tabs .sell[aria-selected='true'] {
    color: var(--down);
    box-shadow: inset 0 -3px 0 var(--down);
  }

  .blk {
    display: grid;
    gap: 5px;
    min-width: 0;
  }

  .blk.sep {
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  .bh {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    margin: 0;
  }

  .lab {
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink);
  }

  .lab.stop {
    color: var(--down);
  }

  .lab.tp {
    color: var(--up);
  }

  .lab.inval {
    color: var(--ink2);
  }

  .bh .warn,
  .hold .warn {
    font-size: var(--fs-12);
    color: var(--warn);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    align-items: center;
  }

  .chips .push {
    margin-left: auto;
  }

  .add {
    min-height: 28px;
    padding: 0 10px;
    border: 1px dashed var(--line2);
    border-radius: 6px;
    background: transparent;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .chip {
    min-height: 26px;
    padding: 0 9px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: transparent;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .add:disabled,
  .chip:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .seg {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .seg .note {
    margin-right: 6px;
  }

  .seg button {
    min-height: 30px;
    padding: 0 12px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: transparent;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .seg button[aria-pressed='true'] {
    border-color: var(--ink2);
    color: var(--ink);
    font-weight: 600;
  }

  .lt .submit {
    min-height: 48px;
    border-radius: 8px;
    font-size: var(--fs-15);
    font-weight: 700;
  }

  .more {
    border-top: 1px solid var(--line);
    padding-top: 6px;
    display: grid;
    gap: 4px;
  }

  .more > summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .fld {
    display: grid;
    gap: 2px;
    color: var(--ink3);
    font-size: var(--fs-12);
    min-width: 0;
  }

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

  /* 기준 칸(사람 값) — 나머지 둘은 서버 답. */
  .note {
    margin: -3px 0 0;
    color: var(--ink2);
  }

  .warn {
    color: var(--warn);
  }

  /* 지금 칸의 답이 아닌 서버 값 — 흐리게(값을 지우지 않는다). */
  .stale {
    opacity: 0.6;
  }

  .check {
    display: flex;
    gap: 6px;
    align-items: baseline;
    color: var(--ink2);
  }

  .held {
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
    flex-wrap: wrap;
  }

  .pr span {
    color: var(--ink3);
  }

  .sub {
    margin: 0;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .pr b {
    font-weight: 500;
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
    text-align: right;
  }

  /* 손절 나가면 시드 대비 % — 주문 창의 한 숫자(정민님 10-18 ③), 다른 줄보다 크게. 음수(이익 고정)는 이익 색. */
  /* 서버 문장 칸 — 숫자 글꼴이 아니라 본문 글꼴, 왼쪽 정렬. */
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
    overflow-wrap: anywhere;
  }

  .rcpt {
    border-top: 1px solid var(--line);
    padding-top: 5px;
  }

  /* 폰(≤ 760px) = 아래 시트 — 기억한 PC 자리(인라인 left/top)를 덮는다. 손잡이로 85vh ↔ 전체 · 접기. */
  @media (max-width: 760px) {
    .ticket {
      left: 0 !important;
      right: 0 !important;
      top: auto !important;
      bottom: calc(0px - var(--vv-bottom)) !important;
      width: 100%;
      max-width: none;
      max-height: 85vh;
      border-radius: 12px 12px 0 0;
      border-bottom: 0;
      overscroll-behavior: contain;
    }

    .ticket.full {
      max-height: 100dvh;
      height: 100dvh;
      border-radius: 0;
    }

    .grip {
      display: flex;
      justify-content: center;
      width: 100%;
      padding: 7px 0 3px;
      border: 0;
      background: transparent;
      cursor: grab;
      touch-action: none;
    }

    .grip i {
      display: block;
      width: 36px;
      height: 4px;
      border-radius: 2px;
      background: var(--line2);
    }

    /* 폰은 옮기지 않는다 — 손잡이 대신 시트 손잡이(.grip). */
    .handle {
      display: none;
    }

    header {
      padding-left: 10px;
    }

    /* 접힌 상자 = 탭 바 위 오른쪽(기억한 PC 자리를 덮는다). */
    .dock {
      left: auto !important;
      top: auto !important;
      right: 12px !important;
      bottom: calc(var(--tabbar-h) + env(safe-area-inset-bottom, 0px) + 10px - var(--vv-bottom)) !important;
      padding: 0 4px 0 6px;
    }

    .open {
      gap: 8px;
      min-height: 44px;
    }

    .dock-room {
      display: block;
      height: 64px;
    }

    /* 글자 · 누르는 자리(2026-10-26 정민님 폰 방향 — 글자 13px 이상, 누르는 자리 44px, 입력 16px). 확인 · 가드 · 거부 흐름은 그대로. */
    .ticket,
    .dock {
      --fs-12: 13px;
    }

    .ticket {
      font-size: 14px;
    }

    .body.lt {
      gap: 14px;
      padding: 10px 16px 16px;
      font-size: 14px;
    }

    .fold {
      width: 44px;
      height: 44px;
    }

    .acct button {
      height: 44px;
      font-size: 14px;
    }

    .nm b {
      font-size: 17px;
    }

    .nm .px {
      font-size: 19px;
    }

    .chg,
    .figs {
      font-size: 14px;
    }

    .hold {
      font-size: 14px;
    }

    .hold select,
    .fld select {
      min-height: 44px;
      font-size: 16px;
    }

    .lab {
      font-size: 14px;
    }

    .chips {
      gap: 8px;
    }

    .add,
    .chip,
    .seg button {
      min-height: 44px;
      font-size: 14px;
    }

    .chip {
      padding: 0 14px;
    }

    .more > summary {
      display: flex;
      align-items: center;
      min-height: 44px;
      font-size: 14px;
    }

    .fld {
      font-size: 13px;
    }

    .check {
      align-items: center;
      min-height: 44px;
    }

    .check input {
      width: 20px;
      height: 20px;
    }

    .submit {
      min-height: 48px;
      font-size: 15px;
    }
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
