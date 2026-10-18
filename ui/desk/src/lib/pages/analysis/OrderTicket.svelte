<script lang="ts">
  /**
   * 주문 창(STAGE-BOUNDARIES §9-6 · P-15 · DESK-1018 §3.1, 정민님 D6 B · D7 가 · D8 가) — 종목분석 위에 떠 있는 주문 상자(정민님
   * 10-19 변경 5: 주문을 여는 곳은 이 상자 하나 — 머리 · 차트 도구줄 · 오른쪽 열에 주문 단추 없음). 접힘 = 화면 오른쪽 아래에 붙은 작은
   * 상자(손잡이 ⋮⋮ · 주문 · 종목 · 실시간 최우선 호가 · 고른 계좌의 보유 수량 · 펼침 표시), 누르면 그 자리에서 주문 창으로 펼쳐지고 접으면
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
   * - 계좌 = 명령 표면의 주문 계좌(Shadow · 모의 KIS · 실거래 토스, 이 시장 것). 실거래 계좌는 켜기 상태를 실거래 집행이 적은 그대로
   *   보이고, 꺼져 있으면 확정이 잠긴다(켜기는 자동매매 페이지).
   * - 매수 = 신규 진입(손절선 필수 — 러너 시나리오의 손절 자리로 미리 채움), 매도 = 보유 로트의 줄이기 · 청산.
   * - 지정가 · 손절 · 익절은 차트의 선과 함께 움직인다(D8 가 — 선을 끌면 칸이, 칸을 고치면 선이). 호가판의 가격을 누르면 지정가로.
   * - 확정: Shadow · 모의 = 버튼 한 번, 실거래 = 밀어서 확정 + 1억 원 이상(또는 금액을 화면이 모르는 주문)은 금액 한 번 더(D7 가).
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
  import { newCommandId, type OrderAccount, type ReceiptSized } from '../../data/commands';
  import { requestJson, type RequestError } from '../../data/http';
  import { parseRuntimeAccount, type LotRow, type RuntimeAccountEnvelope } from '../../data/runtime';
  import { tabPath } from '../../nav';
  import { router } from '../../router.svelte';
  import CommandReceipt from '../../shell/CommandReceipt.svelte';
  import { CommandSend } from '../../shell/commandSend.svelte';
  import SlideConfirm from '../../shell/SlideConfirm.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { liveAccountsPath, parseLiveAccountsModel, type LiveAccountsEnvelope } from '../auto/live';
  import { accountPath } from '../auto/paper';
  import { decimalText, moneyText } from '../auto/view';
  import { orderDraft } from './orderDraft.svelte';
  import WorkingOrders from './WorkingOrders.svelte';
  import LotOrigin from '../../shell/LotOrigin.svelte';
  import { LOT_ORIGIN_WORD } from '../../shell/lotOrigin';
  import { workingOrderOf, type WorkingOrder } from './workingOrders';
  import {
    STEP_MARKS_BP,
    bpText,
    deviationText,
    rText,
    orderPreviewPath,
    parseOrderPreview,
    rateText,
    trimDecimal,
    type OrderPreviewEnvelope,
    type OrderPreviewQuery,
    type SizingStep,
  } from './orderPreview';
  import { parseSellSlots, ppmText, sellSlotPath, slotCauseText, tpReasonDetail, type SellSlotEnvelope } from '../../data/sellSlot';
  import { reasonByCode } from '../../reasons.svelte';
  import { kstStamp, seconds } from '../../format';
  import { now } from '../../now.svelte';
  import {
    LANE_NOTE,
    PLAYBOOK_CHOICES,
    TIF_WORD,
    VENUE_WORD,
    RESTING_SELL_NOTE,
    amountOk as amountFormatOk,
    rBpOf,
    R_TEXT_WHY,
    restingSellNote,
    fieldsOf,
    needsAmountConfirm,
    priceOk,
    sameDecimal,
    tickStep,
    tifChoices,
    type HumanPlaybook,
    type Market,
  } from './orderTicket';
  import { say, term } from '../../glossary';

  /** 관리 방식의 이름 — 플레이북은 러너 플레이북 사전 그대로. */
  function playbookName(value: HumanPlaybook): string {
    return value === 'none' ? '플레이북 없음' : say('playbook', value, value);
  }

  let {
    market,
    symbol,
    name,
    prefill,
    instrumentIds,
    quote,
  }: {
    market: Market;
    symbol: string;
    name: string | null;
    /** 펼칠 때 미리 채울 값 — 손절 = 러너 시나리오 · 보유의 손절 자리(서버 레벨), 가격 = 실시간 현재가(없으면 마지막 일봉 종가). */
    prefill: { stop: string | null; price: string | null };
    instrumentIds: readonly string[];
    /** 실시간 시세(수집기) — 지정가 기본값(매수 = 매도 1호가, 매도 = 매수 1호가)과 머리의 최우선 호가. */
    quote: { price: string | null; bid: string | null; ask: string | null } | null;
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
  const acct = $derived<OrderAccount | null>(accounts.find((a) => a.account_id === orderDraft.account) ?? accounts[0] ?? null);
  const liveRow = $derived(acct?.lane === 'LIVE' ? (liveModel?.data.accounts.find((l) => l.account_id === acct.account_id) ?? null) : null);
  const liveOn = $derived(liveRow?.approval === 'ON');

  $effect(() => {
    // 고른 계좌가 목록에 없으면(처음 · 시장이 바뀜) 첫 계좌(Shadow 가 맨 앞 — 서버 순서).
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
  const draftRaw = $derived(orderDraft.draft());
  const rBp = $derived(orderDraft.basis === 'RISK_R' ? rBpOf(orderDraft.rText) : null);
  const tifs = $derived(acct ? tifChoices(acct.venue, market) : ['DAY' as const]);
  $effect(() => {
    if (!tifs.includes(orderDraft.tif)) orderDraft.tif = 'DAY';
  });

  // ── 서버 미리보기(호가 단위 · 제한폭 · 수수료 · 증권사 현금 · 추격 상한 · 수량) — 칸이 멈춘 뒤, 한 번에 하나 ──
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
      stop_line: entry && priceOk(orderDraft.stop) ? orderDraft.stop.trim() : null,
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

  // ── 호가 한 칸(서버 tick.prev · tick.next 그대로) ──
  // 호가 단위는 가격에만 달렸다 — 수량 칸을 바꾸는 중에도 같은 가격의 답이면 쓴다.
  const tickNow = $derived(pv?.tick && pv.inputs.price && priceOk(orderDraft.limit) && sameDecimal(pv.inputs.price, orderDraft.limit) ? pv.tick : null);
  function step(dir: 1 | -1): void {
    const t = tickNow;
    if (!t) return;
    const next = tickStep(t, dir);
    if (next === null) return;
    orderDraft.setLimit(trimDecimal(next));
  }
  function priceKey(e: KeyboardEvent): void {
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      e.preventDefault();
      step(e.key === 'ArrowUp' ? 1 : -1);
    }
  }

  // ── 수량 세 칸(주 · 금액 · 가용 %) — 기준 칸은 사람 값, 나머지는 서버 답 ──
  const qtyShown = $derived(orderDraft.basis === 'SHARES' ? orderDraft.qty : (sz?.qty ?? ''));
  /** R 칸 — 기준이 R 이면 사람 값, 아니면 비움(R 은 서버가 다른 기준에서 거꾸로 내지 않는다). */
  const rShown = $derived(orderDraft.basis === 'RISK_R' ? orderDraft.rText : '');
  const amountShown = $derived(orderDraft.basis === 'AMOUNT' ? orderDraft.amount : trimDecimal((sell ? sz?.notional : sz?.cash_needed) ?? ''));
  const pctShown = $derived(orderDraft.basis === 'CASH_PCT' ? (orderDraft.pctBp ?? 0) : (sz?.pct_bp_effective ?? 0));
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
  const amountConfirmNeeded = $derived(acct ? needsAmountConfirm(acct.lane, draft, szNow?.notional ?? null) : false);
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
  const built = $derived(acct ? fieldsOf(draft, acct.venue, instrumentId, amountConfirmNeeded && amountOk, devNeeded && devOk) : null);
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
  let reason = $state('');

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

  function fire(): void {
    if (!gate.ok || !acct || !built?.ok || !cmd?.csrf_token) return;
    const token = cmd.csrf_token;
    // 매도 · 추가 매수는 보유 로트가 대상(그 로트의 revision), 신규 매수는 계좌(SYSTEM, 계좌 제어 revision).
    const onLot = sell || adding ? lot : null;
    const target = onLot ? { kind: 'POSITION', id: onLot.position_id } : acct.target;
    const revision = onLot ? onLot.state_revision : acct.revision;
    if (revision === null) return;
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    const verb = sell ? (built.kind === 'EXIT' ? '청산' : '줄이기') : adding ? '추가 매수' : '매수';
    const note = restingSellNote(acct.lane, orderDraft) ? RESTING_SELL_NOTE : null;
    const viaR = orderDraft.basis === 'RISK_R' && built.fields.qty ? ` · R ${orderDraft.rText} 로 정한 ${built.fields.qty}주(주 수로 보냄)` : '';
    sends = [{ send, label: `${verb} · ${acct.account_id}${viaR}`, note }, ...sends].slice(0, RECEIPTS);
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
    orderDraft.place(p.x, p.y);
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
    orderDraft.place(p.x, p.y);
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
  const where = $derived.by(() => {
    const p = orderDraft.pos;
    if (!p) return 'right:24px;bottom:24px';
    const at = clampPos(p.x, p.y);
    return `left:${at.x}px;top:${at.y}px`;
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
        {#if quote?.ask || quote?.bid}
          <span class="q tnum"><i>매도1</i> {quote?.ask ? decimalText(trimDecimal(quote.ask)) : '—'} <i>매수1</i> {quote?.bid ? decimalText(trimDecimal(quote.bid)) : '—'}</span>
        {:else}
          <span class="q dim" use:tip={'실시간 호가를 아직 받지 못함 — 호가판의 수집 상태를 본다'}>호가 대기</span>
        {/if}
        <span class="held" use:tip={heldLine.why}>{heldLine.text}{#if openOrders.length} · 미체결 {openOrders.length}{/if}</span>
        <svg class="chev" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 15l6-6 6 6" /></svg>
      </button>
    </div>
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
          <p class="note" class:warn={!cmd && cmdFail !== null}>{cmd ? reasonText(cmd.order_accounts_blank_reason) : (cmdFail ?? '명령 표면을 읽는 중')}</p>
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
              {#if raiseSend.refused}<p class="why">보내지 않음 — {refusalText(raiseSend.refused)}</p>{/if}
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
              {#if tpSend.refused}<p class="why">보내지 않음 — {refusalText(tpSend.refused)}</p>{/if}
              {#if tpSend.unknown}<p class="why">결과 미확정 — 영수증 확인 {tpSend.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
              {#if tpSend.receipt}<CommandReceipt receipt={tpSend.receipt} />{/if}
            {/if}
          </div>
        {/if}

        <!-- 1. 머리 줄: 매수 · 매도와 실시간 최우선 호가(수집기). -->
        <div class="seg2" role="group" aria-label="매수 · 매도">
          <button type="button" class="buy" aria-pressed={orderDraft.side === 'BUY'} onclick={() => orderDraft.setSide('BUY')}>매수</button>
          <button type="button" class="sell" aria-pressed={orderDraft.side === 'SELL'} onclick={() => orderDraft.setSide('SELL')}>매도</button>
        </div>
        <p class="pr quote" aria-label="실시간 최우선 호가">
          <span>매도 1호가 <b>{quote?.ask ? decimalText(trimDecimal(quote.ask)) : '—'}</b></span>
          <span>매수 1호가 <b>{quote?.bid ? decimalText(trimDecimal(quote.bid)) : '—'}</b></span>
        </p>
        {#if !quote?.ask && !quote?.bid}<p class="sub">실시간 호가를 아직 받지 못함 — 호가판의 수집 상태를 본다(지정가는 마지막 가격으로 채움)</p>{/if}

        {#if orderDraft.side === 'BUY' && lots.length}
          <div class="seg2" role="group" aria-label="새 로트 · 추가 매수">
            <button type="button" aria-pressed={!orderDraft.add} onclick={() => (orderDraft.add = false)}>새 로트 진입</button>
            <button type="button" aria-pressed={orderDraft.add} onclick={() => (orderDraft.add = true)}>보유 로트에 추가</button>
          </div>
        {/if}

        {#if sell || adding}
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
            {#if sell}
              <!-- 리드 10-18(sell_slot 4e02a8961): 전부 매도 = 청산(EXIT, 수량 없음), 줄이기 = 일부만(주 · 금액 · 100 % 미만). 기본 없음. -->
              <div class="seg2" role="group" aria-label="일부 · 전부 매도">
                <button type="button" aria-pressed={!orderDraft.sellAll} onclick={() => (orderDraft.sellAll = false)}>일부 매도(줄이기)</button>
                <button type="button" class="sell" aria-pressed={orderDraft.sellAll} onclick={() => (orderDraft.sellAll = true)}>전부 매도(청산)</button>
              </div>
            {/if}
          {:else}
            <p class="note" class:warn={bookFail !== null && !book}>{book ? '이 계좌에 이 종목의 보유 로트가 없음' : bookFail ? '계좌 장부를 읽지 못함 — 보유 로트를 말하지 못함' : '계좌 장부를 읽는 중'}</p>
          {/if}
        {/if}
        <!-- 장부를 읽지 못함(G2-T3 M5) — 매수 · 매도 어느 쪽이든, 그 전에 읽은 장부가 있으면 그것임을 말한다. -->
        {#if bookFail}<p class="sub warn">계좌 장부를 읽지 못함 — {refusalText(bookFail)}{book ? ' · 보유 로트 · 미체결은 그 전에 읽은 장부' : ' · 보유 로트 · 미체결을 말하지 못함'}</p>{/if}

        <!-- 2. 가격: 지정가 하나 — 기본 = 바로 체결되는 쪽 최우선 호가, ± 는 서버 호가 단위. -->
        <div class="price" role="group" aria-label="지정가">
          <span class="lbl">지정가</span>
          <button type="button" class="tk" aria-label="호가 한 칸 내리기" disabled={!tickNow?.prev} title={tickNow && !tickNow.prev ? reasonText(tickNow.prev_blank_reason) : null} onclick={() => step(-1)}>−틱</button>
          <input class="num" inputmode="decimal" aria-label="지정가" value={orderDraft.limit} oninput={(e) => orderDraft.setLimit(e.currentTarget.value)} onkeydown={priceKey} />
          <button type="button" class="tk" aria-label="호가 한 칸 올리기" disabled={!tickNow?.next} title={tickNow && !tickNow.next ? reasonText(tickNow.next_blank_reason) : null} onclick={() => step(1)}>+틱</button>
        </div>
        {#if defaultPrice}
          <p class="sub" title={defaultPrice.text}>
            기본 가격 {decimalText(trimDecimal(defaultPrice.price))} — {say('orderQuoteBasis', defaultPrice.basis, defaultPrice.basis)} · {say('orderPriceSource', defaultPrice.source, defaultPrice.source)}{defaultPrice.observed_at ? ` · ${kstStamp(defaultPrice.observed_at, now.ms)}` : ''} · {seconds(defaultPrice.age_ms / 1000)} 전 값
          </p>
        {:else if pv}
          <p class="sub">기본 가격 — {reasonText(pv.default_price_blank_reason)}</p>
        {/if}
        <p class="sub">
          <button type="button" class="tb" disabled={!bestFill} onclick={() => bestFill && orderDraft.setLimit(trimDecimal(bestFill))}>{sell ? '매수 1호가로' : '매도 1호가로'}</button>
          {#if pv?.tick}
            · 호가 단위 {decimalText(trimDecimal(pv.tick.size))}
            {#if !pv.tick.aligned}
              · 단위 밖 —
              <button type="button" class="tb" onclick={() => pv?.tick && orderDraft.setLimit(trimDecimal(pv.tick.down))}>{decimalText(trimDecimal(pv.tick.down))}</button>
              /
              <button type="button" class="tb" onclick={() => pv?.tick && orderDraft.setLimit(trimDecimal(pv.tick.up))}>{decimalText(trimDecimal(pv.tick.up))}</button>
            {/if}
          {:else if pv}
            · {reasonText(pv.tick_blank_reason)}
          {/if}
        </p>
        {#if pv?.band}<p class="sub">오늘 제한폭 {decimalText(pv.band.lower)} ~ {decimalText(pv.band.upper)} · 기준가 {pv.band.reference}({pv.band.reference_date} 종가{pv.band.ex_day_actions ? ` · 오늘 기업행동 ${pv.band.ex_day_actions}건 반영` : ''})</p>{:else if pv && market === 'KR'}<p class="sub">제한폭 — {reasonText(pv.band_blank_reason)}</p>{/if}
        {#if !sell && pv}
          {@const cl = pv.chase_limit}
          <!-- T2.6: 예전 시장가 매수의 최대 체결가 — 서버가 러너와 같은 함수 · 패키지로 낸 값을 지정가로 고를 수 있다. -->
          <p class="pr"><span>추격 상한</span><b>{cl ? `≈ ${decimalText(trimDecimal(cl.price))}` : reasonText(pv.chase_limit_blank_reason)}</b></p>
          {#if cl}
            <p class="sub">
              매도 1호가 {decimalText(trimDecimal(cl.basis.ask))} × (1 + {cl.cap_pct}%) 호가 단위 내림{cl.at_upper ? ' · 오늘 상한가에서 멈춤' : ''}{#if cl.basis.observed_at} · {kstStamp(cl.basis.observed_at, now.ms)}{/if} — 예전 시장가 매수가 나가던 최대 체결가, 고르면 이 지정가 그대로 나간다
              <button type="button" class="tb" onclick={() => orderDraft.setLimit(trimDecimal(cl.price))}>이 가격으로</button>
            </p>
          {/if}
        {/if}

        <!-- 3. 수량: 주 · 금액 · 가용 % — 기준 칸만 사람 값, 나머지는 서버 답. -->
        {#if !(sell && orderDraft.sellAll)}
          <div class="qrow" class:r4={!sell} class:stale={!fresh}>
            <label class="fld" class:on={orderDraft.basis === 'SHARES'}>주<input class="num" inputmode="numeric" value={qtyShown} placeholder={orderDraft.basis === 'SHARES' ? '' : '서버 답'} oninput={(e) => orderDraft.typeQty(e.currentTarget.value)} /></label>
            <label class="fld" class:on={orderDraft.basis === 'AMOUNT'}>{sell ? '금액' : '금액(수수료 포함)'}<input class="num" inputmode="decimal" value={amountShown} placeholder={orderDraft.basis === 'AMOUNT' ? '' : '서버 답'} oninput={(e) => orderDraft.typeAmount(e.currentTarget.value)} /></label>
            <div class="fld" class:on={orderDraft.basis === 'CASH_PCT'}>{sell ? '매도 가능 %' : '가용 현금 %'}<b class="pct">{pctShown ? bpText(pctShown) : '—'}</b></div>
            {#if !sell}
              <!-- RISK_R(f67950068): 매수만 — 손절선까지 손실이 R × 1R 이하인 정수 주를 서버가 정한다. -->
              <label class="fld" class:on={orderDraft.basis === 'RISK_R'} title="손절선까지 손실이 R × 1R 이하인 정수 주 — 서버가 정함(주문은 그 주 수로 나감)">R<input class="num" inputmode="decimal" value={rShown} placeholder="예 0.5" oninput={(e) => orderDraft.typeR(e.currentTarget.value)} /></label>
            {/if}
          </div>
          <input
            class="slider"
            type="range"
            min="0"
            max={sell ? 9900 : 10000}
            step="100"
            value={sell ? Math.min(pctShown, 9900) : pctShown}
            aria-label={sell ? '매도 가능 수량의 몫' : '가용 현금의 몫'}
            oninput={(e) => orderDraft.setPct(Number(e.currentTarget.value))}
          />
          <div class="steps" role="group" aria-label="비율 눈금">
            {#each sell ? steps.filter((x) => x.pct_bp < 10000) : steps as s (s.pct_bp)}
              <button type="button" aria-pressed={orderDraft.basis === 'CASH_PCT' && orderDraft.pctBp === s.pct_bp} title={s.qty === null ? reasonText(s.qty_blank_reason) : s.cash_needed ? `필요 현금 ${money(s.cash_needed)}` : null} onclick={() => orderDraft.setPct(s.pct_bp)}>
                {bpText(s.pct_bp)}<small>{s.qty !== null ? `${decimalText(s.qty)}주` : '—'}</small>
              </button>
            {/each}
            {#if sell}
              <button type="button" class="all" title="전부 팔기는 청산 — 판단 순간의 로트 전부(수량을 보내지 않음)" onclick={() => (orderDraft.sellAll = true)}>전부<small>청산</small></button>
            {/if}
          </div>
          {#if sz}
            <p class="pr"><span>{sell ? '매도 가능' : '주문 가능 현금'}</span><b>{sz.capacity ? capacityText(sz.capacity) : reasonText(sz.capacity_blank_reason)}</b></p>
            {#if sz.capacity}<p class="sub">{say('orderCapacitySource', sz.capacity.source, sz.capacity.source)}{#if sz.capacity.as_of} · {kstStamp(sz.capacity.as_of, now.ms)}{/if}</p>{/if}
            {#if orderDraft.basis !== 'SHARES' && sz.qty === null && fresh}<p class="why">{reasonText(sz.qty_blank_reason)}</p>{/if}
            {#if sz.qty === null && sz.min_amount && (orderDraft.basis !== 'SHARES' || !orderDraft.qty)}<p class="sub">1주 {sell ? '금액' : '필요 현금'} {money(sz.min_amount)}</p>{/if}
            {#if orderDraft.basis === 'CASH_PCT' && sz.pct_bp_effective !== null && sz.pct_bp_effective !== orderDraft.pctBp}<p class="sub">실제 몫 {bpText(sz.pct_bp_effective)} — 정수 주로 내림</p>{/if}
            {#if !sell && sz.cash_needed}<p class="pr"><span>필요 현금</span><b>{money(sz.cash_needed)}{sz.fee ? ` (수수료 ${money(sz.fee)})` : ''}</b></p>{/if}
            {#if sell && sz.notional}<p class="pr"><span>매도 금액</span><b>{money(sz.notional)}</b></p>{/if}
            {#each sz.limits_applied as l (l.code)}
              <p class="pr" title={sz.limits_scope}><span>{say('orderLimitCap', l.code, l.code)}</span><b>{decimalText(l.qty_cap)}주까지</b></p>
            {/each}
            {#if sz.limits_applied.length}<p class="sub">{sz.limits_scope}</p>{/if}
          {/if}
        {:else if lot}
          <p class="pr"><span>전부 매도(청산)</span><b>판단 순간의 로트 전부 · 지금 {lot.qty}주</b></p>
          <p class="sub">{slotEnv?.data.sell_all ?? '청산은 러너가 명령을 판단하는 순간의 로트 수량 전부를 판다(수량을 보내지 않음)'}</p>
          {#if sz?.capacity}<p class="sub">매도 가능 {capacityText(sz.capacity)} · {say('orderCapacitySource', sz.capacity.source, sz.capacity.source)}</p>{/if}
        {/if}

        <!-- 4. 호가 거리(서버 판정) — 문턱을 넘으면 확인 하나 더. -->
        {#if szNow?.deviation}
          {@const d = szNow.deviation}
          <p class="pr" class:warn={szNow.deviation_confirm_required === true}><span>호가와 거리</span><b>{deviationText(d)}</b></p>
          {#if d.note}<p class="sub">{d.note}</p>{/if}
        {:else if szNow && priceOk(orderDraft.limit)}
          <p class="sub">호가와 거리 — {reasonText(szNow.deviation_blank_reason)}</p>
        {:else if failNow}
          <p class="why">미리보기 거부 — {refusalText(failNow)}</p>
        {/if}
        {#if devNeeded}
          <label class="check warn"
            ><input type="checkbox" bind:checked={devOk} />
            {#if szNow?.deviation}지정가 확인 — 바로 체결되는 쪽으로 서버 문턱({bpText(szNow.deviation.confirm_at.bp)} 또는 {szNow.deviation.confirm_at.ticks}틱) 넘게 떨어짐{:else if szNow}지정가 확인 — 호가를 읽지 못해 서버가 거리를 재지 못함{:else}지정가 확인 — 미리보기를 받지 못해 서버가 호가와의 거리를 보지 못함{/if}</label
          >
        {/if}

        {#if orderDraft.side === 'BUY' && !adding}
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
        {:else if adding}
          <p class="sub">추가 매수 — 평단 아래도 되지만 그 로트의 손절(무효화선) 위에서만(러너 규칙). 손절 · 익절 · 관리 방식은 그 로트의 것 그대로이고, 사람의 추가 매수는 그 로트의 위험 예산을 늘린다</p>
        {/if}
        {#if !sell && orderDraft.basis === 'RISK_R'}
          <!-- 5. R 기준 — 서버 sizing.risk_r 그대로(1R · NAV 와 그 시각 · 손절까지 손실). 주문은 서버가 정한 주 수를 SHARES 로. -->
          <div class="rbox" class:stale={!fresh} aria-label="R 기준 수량">
            {#if rBp === null}
              <p class="why">{R_TEXT_WHY}</p>
            {:else if sz?.risk_r}
              {@const rr = sz.risk_r}
              <p class="pr" title={rr.r_unit?.rate.basis_text ?? null}>
                <span>1R {rr.r_unit?.rate.basis_label ?? ''}</span><b>{rr.r_unit ? `${money(rr.r_unit.amount)} = NAV × ${rr.r_unit.rate.rate_bp !== null ? bpText(rr.r_unit.rate.rate_bp) : '비율'}` : reasonText(rr.r_unit_blank_reason)}</b>
              </p>
              {#if rr.r_unit}<p class="sub">{rr.r_unit.package}{rr.r_unit.rate.policy_name ? ` · ${rr.r_unit.rate.policy_name}` : ''} — 패키지 기준 비율(등급 단계 · 섹터 역할 미적용), 이 진입의 실제 위험이 아님</p>{/if}
              <p class="pr"><span>NAV(러너 자본 기준)</span><b>{rr.nav ? money(rr.nav.amount) : reasonText(rr.nav_blank_reason)}</b></p>
              {#if rr.nav}
                <p class="sub" class:warn={rr.nav.stale || !rr.nav.as_of}>
                  {rr.nav.as_of ? `${kstStamp(rr.nav.as_of, now.ms)} 게시` : '게시 시각 없음'}{rr.nav.age_ms !== null ? ` · ${seconds(rr.nav.age_ms / 1000)} 전` : ''}{rr.nav.stale ? ` — 지난 값(${rr.nav.stale_after_ms !== null ? `${seconds(rr.nav.stale_after_ms / 1000)} 넘음` : '규칙 넘음'}): R 로 수량을 정하지 않음` : rr.nav.stale_after_ms !== null ? ` — ${seconds(rr.nav.stale_after_ms / 1000)} 넘으면 지난 값` : ''}{rr.nav.at_cost ? ` · 원가로 센 보유 ${rr.nav.at_cost}건` : ''}
                </p>
              {/if}
              <p class="pr"><span>R {rr.r_multiple} → 손실 한도</span><b>{rr.loss_budget ? money(rr.loss_budget) : reasonText(rr.loss_budget_blank_reason)}</b></p>
              <p class="pr" title={rr.formula}>
                <span>손절 {rr.stop_line ? decimalText(trimDecimal(rr.stop_line)) : '—'}{rr.stop_source ? `(${say('orderStopSource', rr.stop_source, rr.stop_source)})` : ''} · 1주당</span><b>{rr.stop_distance ? money(rr.stop_distance) : reasonText(rr.stop_distance_blank_reason ?? rr.stop_line_blank_reason)}</b>
              </p>
              {#if rr.loss_at_stop}<p class="sub">이 수량의 손절까지 손실 {money(rr.loss_at_stop)}{rr.loss_at_stop_r_bp !== null ? ` · ${rText(rr.loss_at_stop_r_bp)}` : ''}{rr.fees && rr.fee_in_loss ? ` · 수수료 · 세금 매수 ${money(rr.fees.entry)} · 매도 ${money(rr.fees.exit)} 포함` : ''}</p>{/if}
              {#if !rr.fee_in_loss}<p class="sub">손실에 수수료 · 세금 미포함</p>{/if}
              {#if sz.qty}<p class="sub warn">주문은 {decimalText(sz.qty)}주(주 수)로 나감 — 서버 주문 문은 R 기준을 받지 않아 미리보기가 R 로 정한 주 수를 보낸다</p>{/if}
            {:else if sz && fresh}
              <p class="why">{reasonText(sz.risk_r_blank_reason ?? sz.qty_blank_reason)}</p>
            {/if}
            {#if adding}<p class="sub">손절 = 이 로트의 지금 손절(서버가 러너 장부에서 읽음)</p>{:else if !orderDraft.stop.trim()}<p class="sub">손절선 칸을 적으면 R 로 수량을 정한다</p>{/if}
          </div>
        {/if}
        {#if !sell && pv}
          <!-- 주문 문 판정(서버 door — 러너 문 규칙의 미리 판정, G2-T3 L5). 거부면 그 문장, 판정 못 하면 그 사유. -->
          {#if pv.door?.verdict === 'REFUSED'}
            <p class="why" class:stale={!fresh} title={pv.door.detail ?? null}>{pv.door.text}</p>
          {:else if !pv.door && pv.door_blank_reason}
            <p class="sub" class:stale={!fresh}>문 규칙 미리 판정 — {reasonText(pv.door_blank_reason)}</p>
          {/if}
        {/if}
        {#if !sell && pv}
          {@const rk = pv.risk}
          <!-- 위험 줄 — 서버 risk(모든 수량 기준, 손실에 매수 · 매도 수수료 포함). 화면은 손실을 계산하지 않는다. -->
          <div class="rbox" class:stale={!fresh} aria-label="손절까지 손실">
            {#if rk}
              <!-- 정민님 10-18 ③: 한 숫자 = 손절 나갔을 때 시드(NAV) 대비 % — 신규 = 이 주문, 추가 = 추가 뒤 로트 전체(서버 loss_at_stop_nav_bp, 부호 있음). -->
              <p class="pr head" class:warn={rk.stale} title={rk.formula}>
                <span>손절 나가면 시드 대비{rk.scope ? `(${say('orderRiskScope', rk.scope, rk.scope)})` : ''}</span><b class:gain={(rk.loss_at_stop_nav_bp ?? 0) < 0}>{rk.loss_at_stop_nav_bp !== null ? bpText(rk.loss_at_stop_nav_bp) : reasonText(rk.loss_at_stop_blank_reason)}</b>
              </p>
              {#if (rk.loss_at_stop_nav_bp ?? 0) < 0}<p class="sub">손절이 로트 손익분기 위 — 손절에 나가도 이익(고정된 이익)</p>{/if}
              <p class="sub">
                손절 {rk.stop ? decimalText(trimDecimal(rk.stop.price)) : '—'}까지 손실 {rk.loss_at_stop ? `${moneyText(trimDecimal(rk.loss_at_stop), rk.currency)}${rk.loss_at_stop_r ? ` · ${rk.loss_at_stop_r}R` : ''}` : reasonText(rk.loss_at_stop_blank_reason)}
              </p>
              <p class="sub">
                {rk.stop ? say('orderStopSource', rk.stop.source, rk.stop.source) : reasonText(rk.stop_blank_reason)}{#if rk.scope === 'LOT_AFTER_ADD' && rk.lot}{` · ${rk.lot.qty_after ? `${decimalText(rk.lot.qty_after)}주` : reasonText(rk.lot.qty_after_blank_reason)}(보유 ${decimalText(rk.lot.held_qty)} + 추가 ${rk.lot.add_qty ? decimalText(rk.lot.add_qty) : '—'})`}{:else}{rk.qty ? ` · ${decimalText(rk.qty)}주(${say('orderQtySource', rk.qty_source, rk.qty_source ?? '')})` : ''}{/if}{rk.fees && rk.fee_in_loss ? ` · 수수료 · 세금 매수 ${moneyText(trimDecimal(rk.fees.entry), rk.currency)} · 매도 ${moneyText(trimDecimal(rk.fees.exit), rk.currency)} 포함` : ''}{!rk.fee_in_loss ? ' · 손실에 수수료 · 세금 미포함' : ''}
              </p>
              {#if rk.scope === 'LOT_AFTER_ADD' && rk.lot}
                <p class="sub">보유분 평단 {decimalText(trimDecimal(rk.lot.held_avg_price))} · 원가 {moneyText(trimDecimal(rk.lot.held_cost), rk.currency)} · 남은 진입 수수료 {rk.lot.held_entry_fee ? moneyText(trimDecimal(rk.lot.held_entry_fee), rk.currency) : reasonText(rk.lot.held_entry_fee_blank_reason)}</p>
              {/if}
              {#if rk.loss_at_stop && rk.loss_at_stop_r === null && rk.loss_at_stop_r_blank_reason}<p class="sub">R — {reasonText(rk.loss_at_stop_r_blank_reason)}</p>{/if}
              {#if rk.stale}<p class="sub warn">NAV 가 지난 값 — {rk.stale_cause?.text ?? say('orderRefusal', 'NAV_STALE', 'NAV_STALE')}</p>{/if}
            {:else}
              <p class="sub">손절까지 손실 — {reasonText(pv.risk_blank_reason)}</p>
            {/if}
          </div>
        {/if}
        {#if adding}
          <ContractGap field="주문 창 · 추가 매수의 위험 예산 ₩A → ₩B" reason="ui.order_preview.v2 에 risk.lot_budget 없음 — T3(DESK-1018 §4.1 C1)" />
        {/if}

        <!-- 6. 보유 묶음 · 매도 자리(ui.sell_slot.v1, T2.5) — 서버가 보낸 상태 · 주문 · 익절선 · 손절선 · 매수 1호가 그대로. -->
        {#if lots.length || mySlots.length}
          <div class="held" aria-label="보유 묶음 · 매도 자리">
            {#each lots as l (l.position_id)}
              <p class="pr"><span>보유 {l.qty}주 · 평단 {l.avg_price}</span><b>{l.origin && LOT_ORIGIN_WORD[l.origin] ? LOT_ORIGIN_WORD[l.origin] : ''}</b></p>
            {/each}
            {#each mySlots as sl (sl.instrument_id)}
              <p class="pr" class:warn={sl.state === null || sl.state === 'EXITING' || sl.state === 'SWITCHING'} title={slotEnv?.data.rule ?? null}>
                <span>걸린 매도(한 번에 하나)</span><b>{sl.state === null ? '읽지 못함' : say('sellSlotState', sl.state, sl.state)}</b>
              </p>
              {#if sl.state === null}<p class="sub warn">{reasonText(sl.state_blank_reason)}</p>{/if}
              {#if sl.order}
                {@const o = sl.order}
                {@const cause = slotCauseText(o.cause, slotEnv?.data.auto_take_profit ?? null, (c) => reasonByCode(c, ['exit', 'pm'])?.ko ?? null)}
                {#if cause}<p class="sub" title={o.cause}>낸 까닭 — {cause}</p>{/if}
                <p class="sub">
                  {say('sellSlotOrderKind', o.kind, o.kind)} · {o.order_type === 'LIMIT' ? `지정가 ${o.price ? decimalText(trimDecimal(o.price)) : reasonText(o.price_blank_reason)}` : `시장가 — ${reasonText(o.price_blank_reason)}`} × {decimalText(trimDecimal(o.qty))}주{o.filled !== '0' ? ` (체결 ${decimalText(trimDecimal(o.filled))}주)` : ''} · {say('sellSlotVenueState', o.venue_state, o.venue_state)}{sl.orders_open !== null && sl.orders_open > 1 ? ` · 우리 매도 미종료 ${sl.orders_open}건` : ''}
                </p>
              {:else}
                <p class="sub">{reasonText(sl.order_blank_reason)}</p>
              {/if}
              {#each sl.take_profits as tp (`${tp.position_id}:${tp.kind}`)}
                {@const detail = tp.reason ? tpReasonDetail(tp.reason) : null}
                <p class="pr" class:warn={tp.reason?.code === 'DESK_TP_NEAR_STOP'}>
                  <span>{say('sellSlotTpKind', tp.kind, tp.kind)} {decimalText(trimDecimal(tp.line))} × {decimalText(trimDecimal(tp.qty_on_touch))}주</span><b>{tp.status === null ? '걸렸는지 읽지 못함' : say('sellSlotTpStatus', tp.status, tp.status)}</b>
                </p>
                <p class="sub" title={`거는 구간 기준 — ${say('sellSlotBandBasis', tp.band.basis, tp.band.basis)} · TP_ARM ${ppmText(tp.band.tp_arm_atr_ppm)} × ATR · NEAR_STOP_DISARM ${ppmText(tp.band.near_stop_disarm_atr_ppm)} × ATR [U]`}>
                  {tp.reason ? `${term('sellSlotReason', tp.reason.code)?.text ?? tp.reason.code}${detail ? ` — ${detail}` : ''}` : reasonText(tp.status_blank_reason)}
                </p>
                <p class="sub">
                  거는 구간 {decimalText(trimDecimal(tp.band.rest_from))} 이상 · 손절선 가까움 {tp.band.near_stop ? `${decimalText(trimDecimal(tp.band.near_stop))} 이하에서 거둠` : reasonText(tp.band.near_stop_blank_reason)} · {say('sellSlotBandBasis', tp.band.basis, tp.band.basis)}{tp.band.atr ? ` (ATR ${decimalText(trimDecimal(tp.band.atr))})` : ''}
                </p>
              {:else}
                <p class="pr"><span>익절선</span><b>{sl.take_profits_blank_reason ? reasonText(sl.take_profits_blank_reason) : '지켜보는 익절선 없음'}</b></p>
              {/each}
              {#each sl.stops as st (`${st.position_id}:${st.kind}`)}
                <p class="pr">
                  <span>{say('sellSlotStopKind', st.kind, st.kind)} {decimalText(trimDecimal(st.price))} × {decimalText(trimDecimal(st.qty))}주</span><b>{st.near_stop ? `가까움 ${decimalText(trimDecimal(st.near_stop))}` : '가까움 구간 없음'}</b>
                </p>
                {#if !st.near_stop}<p class="sub">{reasonText(st.near_stop_blank_reason)}</p>{/if}
              {/each}
              <p class="pr">
                <span>매수 1호가(서버가 견준 값)</span><b>{sl.bid ? `${decimalText(trimDecimal(sl.bid.price))} · 추정` : '—'}</b>
              </p>
              <p class="sub">{sl.bid ? `${sl.bid.observed_at ? kstStamp(sl.bid.observed_at, now.ms) : '시각 없음'} — 러너는 자기 판단 회차의 매수 1호가로 다시 견준다` : reasonText(sl.bid_blank_reason)}</p>
            {/each}
            <!-- 시스템 익절의 출처(T2 81367459) — 강한 저항대 판단의 매도 행, 완료봉에서 판단해 시장가로 나감(미리 걸어 두는 익절선 아님). 서버 문장 그대로. -->
            {#if slotEnv?.data.auto_take_profit && lots.length}
              {@const auto = slotEnv.data.auto_take_profit}
              <p class="pr"><span>시스템 익절</span><b class="txt">강한 저항대 판단 — 시장가</b></p>
              {#each auto.rows as r (r.row)}
                <p class="sub" title={`${r.row} · ${r.code}`}>{r.text}</p>
              {/each}
              <p class="sub">{auto.order}</p>
              <p class="sub">{auto.tp2}</p>
              <p class="sub">{auto.person_lot}</p>
            {/if}
            {#if slotEnv && mySlots.length === 0 && lots.length}
              <p class="sub">매도 자리 — {slotEnv.data.slots_blank_reason ?? reasonText(slotEnv.data.runtime_source.blank_reason, slotEnv.data.runtime_source.status)}</p>
            {:else if slotFail && lots.length}
              <p class="why">매도 자리를 읽지 못함 — {refusalText(slotFail)}</p>
            {:else if !slotEnv && lots.length}
              <p class="sub">매도 자리를 읽는 중</p>
            {/if}
            {#if sell && slotEnv}
              {@const said = mySlots.filter((x) => x.person_sell !== null)}
              <!-- 이 매도가 자리에 하는 일 — 서버가 자리 상태마다 정한 문장(person_sell, ccac2dc9f) 그대로. 그 전 서버는 규칙 문장. -->

              {#each mySlots.filter((x) => x.person_sell === null && x.person_sell_blank_reason) as sl (sl.instrument_id)}
                <p class="pr warn"><span>이 매도가 하는 일</span><b class="txt">말하지 못함 — {reasonText(sl.person_sell_blank_reason)}</b></p>
              {/each}
              {#each said as sl (sl.instrument_id)}
                <p class="pr warn" title={sl.person_sell?.code ? `거치는 보류 ${sl.person_sell.code} · 효과 ${sl.person_sell.effect}` : `효과 ${sl.person_sell?.effect ?? ''} · ${reasonText(sl.person_sell?.code_blank_reason)}`}>
                  <span>이 매도가 하는 일</span><b class="txt">{sl.person_sell?.text}</b>
                </p>
              {:else}
                <p class="sub warn">이 매도도 같은 자리 — {slotEnv.data.rule}</p>
              {/each}
              {#if slotEnv.data.sell_all && !orderDraft.sellAll}<p class="sub">{slotEnv.data.sell_all}</p>{/if}
            {/if}
          </div>
          <ContractGap field="주문 창 · 매도 자리의 백업 손절(backup_stop)" reason="ui.sell_slot.v1 에 backup_stop 없음 — DESK-1018 §4.2 C2, T2.5 후속" />
          <ContractGap field="주문 창 · 매도 자리 전환 기록(history)" reason="ui.sell_slot.v1 에 history 없음 — DESK-1018 §4.2 C2, T2.5 후속" />
        {/if}

        <label class="fld">
          체결 조건
          <select bind:value={orderDraft.tif}>
            {#each tifs as t (t)}<option value={t}>{TIF_WORD[t]}</option>{/each}
          </select>
        </label>

        <!-- 7. 미리보기 줄 — 서버 값 그대로. -->
        <div class="prev" class:stale={!fresh} aria-label="미리보기">
          {#if pv && orderDraft.side === 'BUY' && !adding && orderDraft.playbook !== 'none'}
            {@const pz = pv.playbook_zone}
            <!-- §9-3 X3: 플레이북 진입의 무효선 X — 러너가 게시한 합류 띠로 러너와 같은 함수가 낸 추정. -->
            <p class="pr" class:warn={pz?.below_entry === false}>
              <span>무효선 X</span>
              <b>{pz ? `≈ ${pz.x}${pz.below_entry === false ? ' — 진입가 이상이라 러너가 거부함' : ''}` : reasonText(pv.playbook_zone_blank_reason)}</b>
            </p>
            {#if pz}<p class="sub">존 {pz.zone.lo}–{pz.zone.hi} · {pz.zone.holds_price ? '가격을 품은 띠' : '가격 아래 지지 띠'}{#if pz.observed_at} · {kstStamp(pz.observed_at, now.ms)} 관측{/if}{#if pz.entry} · 진입가 {pz.entry.price}{/if} 기준 추정 — 러너가 판단 회차에 자기 보기로 다시 정한다</p>{/if}
          {/if}
          {#if pv}
            <p class="pr"><span>수수료 · 세금(한 번 체결)</span><b>{pv.fee ? moneyText(trimDecimal(pv.fee.amount), pv.fee.currency) : reasonText(pv.fee_blank_reason)}</b></p>
            {#if pv.lane !== 'SHADOW'}<p class="pr"><span>증권사 주문가능</span><b>{pv.broker_cash?.orderable_cash ? moneyText(pv.broker_cash.orderable_cash, pv.broker_cash.currency) : reasonText(pv.broker_cash_blank_reason)}</b></p>{/if}
            {#if pv.lane === 'LIVE'}
              {@const bl = pv.broker_limits}
              {#if bl}
                {#if sell}<p class="pr"><span>증권사 판매가능</span><b>{bl.sellable_quantity !== null ? `${bl.sellable_quantity}주` : reasonText(bl.sellable_quantity_blank_reason)}</b></p>{/if}
                <p class="pr"><span>증권사 상하한가</span><b>{bl.price_limit ? `${bl.price_limit.lower ?? '—'} ~ ${bl.price_limit.upper ?? '—'}` : reasonText(bl.price_limit_blank_reason)}</b></p>
                <p class="pr"><span>증권사 수수료율</span><b>{bl.commission_rate !== null ? rateText(bl.commission_rate) : reasonText(bl.commission_rate_blank_reason)}</b></p>
                <p class="sub" class:warn={bl.stale}>{bl.basis}{bl.observed_at ? ` · ${kstStamp(bl.observed_at, now.ms)} 읽음` : ''}{bl.stale ? ' · 15분 넘게 지난 값' : ''}</p>
              {:else}
                <p class="pr"><span>증권사 한도</span><b>{reasonText(pv.broker_limits_blank_reason)}</b></p>
              {/if}
            {/if}
            {#if !fresh && !failNow}<p class="sub">지금 칸의 미리보기를 받는 중 — 흐린 값은 앞 칸의 답</p>{/if}
          {:else if !failNow}
            <p class="sub">{acct ? '미리보기를 받는 중' : '계좌가 없어 미리보기 없음'}</p>
          {/if}
          {#if book?.data.account}
            <p class="pr"><span>장부 현금 · 예약</span><b>{moneyText(book.data.account.cash, book.data.account.currency)} · {moneyText(book.data.account.reserved, book.data.account.currency)}</b></p>
            {#if pv}<p class="sub">{pv.buying_power_rule}</p>{/if}
          {/if}
          {#each pv?.gaps ?? [] as g (g.field)}<ContractGap field={`주문 미리보기 · ${g.field}`} reason={g.reason} compact />{/each}
        </div>

        <label class="fld">사유<input bind:value={reason} maxlength={cmd?.limits.reason_max_chars ?? 500} placeholder="왜 이 주문을 내는가" /></label>
        {#if amountConfirmNeeded}
          <label class="check warn"><input type="checkbox" bind:checked={amountOk} /> 금액 확인 — {amountLine}</label>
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
          <button type="button" class="submit" class:buy={orderDraft.side === 'BUY'} class:sell aria-disabled={!gate.ok} onclick={fire}>
            {verb} · 지정가 · {acct ? VENUE_WORD[acct.venue] : '계좌 없음'}
          </button>
        {/if}
        {#if gate.why}<p class="why">{gate.why}</p>{/if}

        {#each sends as s (s.send.commandId)}
          <div class="rcpt">
            <p class="dim">{s.label}</p>
            {#if s.send.refused}<p class="why">보내지 않음 — {refusalText(s.send.refused)}</p>{/if}
            {#if s.send.unknown}<p class="why">결과 미확정 — 영수증 확인 {s.send.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
            {#if s.send.receipt}
              <CommandReceipt receipt={s.send.receipt} note={s.note} />
              {#if s.send.receipt.sized}<p class="sub">{sizedText(s.send.receipt.sized)}</p>{/if}
            {/if}
          </div>
        {/each}

        <WorkingOrders orders={working} {acct} {liveOn} {market} {symbol} band={pv?.band ?? null} loaded={book !== null} />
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
    width: 360px;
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
    font-size: var(--fs-15);
    font-weight: 700;
    color: var(--ink);
  }

  .nm {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--ink2);
  }

  .code {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .q {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }

  .q i {
    font-style: normal;
    font-family: var(--f-sans);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .held {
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

  .tb {
    font: inherit;
    font-size: var(--fs-12);
    border: 0;
    background: transparent;
    color: var(--ink2);
    cursor: pointer;
    padding: 0 2px;
  }

  .tb:disabled {
    color: var(--ink3);
    cursor: default;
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

  .fld {
    display: grid;
    gap: 2px;
    color: var(--ink3);
    font-size: var(--fs-12);
    min-width: 0;
  }

  .fld em {
    font-style: normal;
    color: var(--warn);
    margin-left: 4px;
  }

  .fld input,
  .fld select,
  .price input {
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
  .fld.on {
    color: var(--ink);
  }

  .fld.on input {
    border-color: var(--ink3);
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

  .row2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .price {
    display: grid;
    grid-template-columns: auto auto minmax(0, 1fr) auto;
    gap: 4px;
    align-items: center;
  }

  .price .lbl {
    color: var(--ink3);
    margin-right: 2px;
  }

  .tk {
    font: inherit;
    font-size: var(--fs-12);
    border: 1px solid var(--line2);
    background: var(--s2);
    color: var(--ink);
    border-radius: 4px;
    padding: 4px 7px;
    cursor: pointer;
  }

  .tk:disabled {
    color: var(--ink3);
    cursor: default;
  }

  .qrow {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.3fr) minmax(0, 0.9fr);
    gap: 6px;
    align-items: end;
  }

  .qrow.r4 {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.3fr) minmax(0, 0.9fr) minmax(0, 0.8fr);
  }

  .rbox {
    display: grid;
    gap: 2px;
    border-top: 1px solid var(--line);
    padding-top: 5px;
  }

  .pct {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    font-weight: 500;
    color: var(--ink);
    font-size: var(--fs-13);
    padding: 5px 0;
    text-align: right;
  }

  /* 지금 칸의 답이 아닌 서버 값 — 흐리게(값을 지우지 않는다). */
  .stale {
    opacity: 0.6;
  }

  .slider {
    width: 100%;
    margin: 0;
    accent-color: var(--ink2);
  }

  .steps {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    gap: 4px;
  }

  .steps button {
    font: inherit;
    font-size: var(--fs-12);
    display: grid;
    gap: 1px;
    justify-items: center;
    border: 1px solid var(--line);
    background: transparent;
    color: var(--ink2);
    border-radius: 4px;
    padding: 3px 0;
    cursor: pointer;
  }

  .steps button[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink3);
    font-weight: 600;
  }

  .steps .all {
    color: var(--down);
  }

  .steps small {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    color: var(--ink3);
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

  .prev,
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

  .quote b {
    color: var(--ink);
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
  .pr.head b {
    font-size: 1.15em;
    font-weight: 600;
    color: var(--ink);
  }

  .pr.head b.gain {
    color: var(--ok);
  }

  /* 서버 문장 칸 — 숫자 글꼴이 아니라 본문 글꼴, 왼쪽 정렬. */
  .pr b.txt {
    font-family: inherit;
    font-variant-numeric: normal;
    text-align: left;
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
    overflow-wrap: anywhere;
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

  /* 폰(≤ 760px) = 아래 시트 — 기억한 PC 자리(인라인 left/top)를 덮는다. 손잡이로 85vh ↔ 전체 · 접기. */
  @media (max-width: 760px) {
    .ticket {
      left: 0 !important;
      right: 0 !important;
      top: auto !important;
      bottom: 0 !important;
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

    /* 접힌 상자 = 탭 바 위 오른쪽(기억한 PC 자리를 덮는다). 호가는 펼친 시트에서. */
    .dock {
      left: auto !important;
      top: auto !important;
      right: 12px !important;
      bottom: calc(var(--tabbar-h) + env(safe-area-inset-bottom, 0px) + 12px) !important;
      padding: 0 4px 0 6px;
    }

    .dock .q {
      display: none;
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
