/**
 * 주문 창(STAGE-BOUNDARIES §9-6 · P-15 · DESK-1018 §3.1) — 칸을 서버 주문 칸으로 옮기는 규칙. 화면은 계산하지 않는다: 호가 단위 ·
 * 가격 범위 · 수수료 · 수량(% · 금액 → 주) · 매수가능 · 매도가능은 서버 미리보기 · 주문 문(door)의 것이고, 여기서는 칸의 형식과 서버
 * 입구가 다시 거를 규칙(신규 매수의 손절선 · 지정가 · 거래처가 받는 체결 조건)을 보내기 전에 미리 알려 줄 뿐이다.
 *
 * 지정가만(T2.6, 정민님 2026-10-18 결정 8): 사람 주문은 모두 `LIMIT` — 시장가 단추는 없다(서버가 `DESK_ORDER_MARKET_REMOVED` 로 거부).
 * 수량은 주 · 금액 · 가용 % 중 하나로 묻는다: 금액 · % 는 `qty_basis` 와 그 값만 보내고 주 수는 서버 주문 문이 받는 순간 정한다.
 */
import type { OrderAccount, OrderFields, OrderKind } from '../../data/commands';
import type { OrderLine } from './CandleChart.svelte';
import type { PreviewTick, QtyBasis } from './orderPreview';

export type Side = 'BUY' | 'SELL';
export type Tif = 'DAY' | 'OPG' | 'CLS';
export type Market = 'KR' | 'US';
/**
 * 신규 매수 lot 의 관리 방식(STAGE-BOUNDARIES §9-3 · 정민님 2026-10-14) — 없음(기본) 또는 정민님이 고른 플레이북 하나. 철자는 러너의
 * 플레이북 코드(`stock_strategy::playbook::Playbook::code()`). 화면은 고르지 않는다(추천 없음).
 */
export type HumanPlaybook = 'none' | 'PB_PULL' | 'PB_BRK';

/** 관리 방식 고르기 — 각 선택이 관리에 무엇을 뜻하는지 한 줄(러너 동작을 옮긴 설명, 판정 아님). 순서는 선언 순. */
export const PLAYBOOK_CHOICES: readonly { value: HumanPlaybook; line: string }[] = [
  { value: 'none', line: '손절은 올리기만 · 본전 손절 · 추적 손절 · 보호 매도로 관리한다. 스캔의 존은 쓰지 않는다' },
  { value: 'PB_PULL', line: '위 관리에 더해 스캔이 이 종목에 그린 존으로 눌림 플레이북 규칙을 따른다. 존을 읽지 못하면 러너가 주문을 받지 않는다' },
  { value: 'PB_BRK', line: '위 관리에 더해 스캔이 이 종목에 그린 존으로 돌파 플레이북 규칙을 따른다. 존을 읽지 못하면 러너가 주문을 받지 않는다' },
];

export interface Draft {
  market: Market;
  side: Side;
  /** 수량 기준 — 주(SHARES, `qty`) · 금액(AMOUNT, `amount`) · 가용 %(CASH_PCT, `pctBp`). */
  basis: QtyBasis;
  qty: string;
  /** AMOUNT: 계좌 통화 금액(국장 원 정수 · 미장 소수 넷째 자리까지). */
  amount: string;
  /** CASH_PCT: 가용(매수 = 주문 가능 현금, 매도 = 매도 가능 수량)의 몫, bp 1–10000. */
  pctBp: number | null;
  /** RISK_R(매수만): R 배수 글(`0.5`) — 서버에는 bp 로(`rBpOf`). */
  rText?: string;
  /**
   * RISK_R: 지금 칸에 대한 서버 미리보기의 주 수(`sizing.qty`) — 서버 주문 문은 RISK_R 을 받지 않으므로 이 주 수를 SHARES 로 보낸다.
   * 창이 미리보기 답을 넣는다(화면은 주 수를 계산하지 않는다).
   */
  riskQty?: string | null;
  limit: string;
  stop: string;
  tp: string;
  tif: Tif;
  /** 매도: 고른 로트 전량(청산) — 아니면 수량만큼 줄이기. */
  sellAll: boolean;
  /** 매수: 관리 방식(없음 = 칸을 보내지 않음). */
  playbook: HumanPlaybook;
  /** 매수: 고른 보유 로트에 추가 매수(ADD, §9-3) — 아니면(없음 포함) 새 로트 진입. 손절 · 익절 · 관리 방식은 그 로트의 것. */
  add?: boolean;
}

const DECIMAL = /^\d+(\.\d+)?$/;

/**
 * 끈 가격을 칸에 적는 자릿수 — 서버 입구가 받는 시장 자릿수(국장 원 단위 · 미장 소수 넷째까지) 안에서, 미장 1달러 이상은 센트.
 * 호가 단위에 맞추는 일은 서버 미리보기 · 사전 검사의 것(여기서 단위를 만들지 않는다).
 */
export function priceDigits(market: Market, price: number): number {
  if (market === 'KR') return 0;
  return price >= 1 ? 2 : 4;
}

export function priceString(market: Market, price: number): string {
  return Math.max(0, price).toFixed(priceDigits(market, price));
}

/** 거래처가 받는 체결 조건(서버 execution.rs: KIS 모의 · Shadow = 당일만, 토스 = 당일 · 시가(국장) · 종가(미장 — 지정가라 늘 받음)). */
export function tifChoices(venue: OrderAccount['venue'], market: Market): Tif[] {
  if (venue !== 'TOSS') return ['DAY'];
  return market === 'KR' ? ['DAY', 'OPG'] : ['DAY', 'CLS'];
}

export const TIF_WORD: Record<Tif, string> = { DAY: '당일', OPG: '시가 단일가', CLS: '종가(장 마감)' };

function positive(text: string): number | null {
  const t = text.trim();
  if (!DECIMAL.test(t)) return null;
  const n = Number(t);
  return n > 0 ? n : null;
}

/** 0보다 큰 10진 가격 글인가(서버에 보낼 형식) — 아니면 미리보기에 싣지 않는다. */
export function priceOk(text: string): boolean {
  return positive(text) !== null;
}

/** 금액 칸의 형식 — 서버 입구의 자릿수(국장 원 정수, 미장 소수 넷째까지)와 같은 규칙, 반올림하지 않는다. */
export function amountOk(market: Market, text: string): boolean {
  const t = text.trim();
  const re = market === 'KR' ? /^\d+$/ : /^\d+(\.\d{1,4})?$/;
  return re.test(t) && Number(t) > 0;
}

/** R 배수 칸의 규칙(서버 `r_bp`: 정수 1–100000, 1R = 10000). */
export const R_TEXT_WHY = 'R 배수 — 0보다 크고 10R 이하, 소수 넷째 자리까지(예: 0.5)';

/**
 * R 배수 글 → bp(`0.5` → 5000, `1.25` → 12500) — 단위 변환만(정수 산술, 반올림하지 않음). 형식 밖 · 0 · 10R 초과는 null.
 */
export function rBpOf(text: string): number | null {
  const m = /^(\d+)(?:\.(\d{1,4}))?$/.exec(text.trim());
  if (!m) return null;
  const bp = Number(m[1]) * 10000 + Number((m[2] ?? '').padEnd(4, '0'));
  return Number.isSafeInteger(bp) && bp >= 1 && bp <= 100000 ? bp : null;
}

/** 차트에 그릴 선 — 지정가, 손절 · 익절(매수). 형식이 맞지 않는 칸은 선을 긋지 않는다. */
export function linesOf(d: Draft): OrderLine[] {
  const out: OrderLine[] = [];
  const limit = positive(d.limit);
  if (limit !== null) out.push({ key: 'limit', price: limit, title: `지정가 ${d.limit.trim()}`, tone: 'limit' });
  if (d.side === 'BUY' && !d.add) {
    const stop = positive(d.stop);
    if (stop !== null) out.push({ key: 'stop', price: stop, title: `손절 ${d.stop.trim()}`, tone: 'stop' });
    const tp = positive(d.tp);
    if (tp !== null) out.push({ key: 'tp', price: tp, title: `익절 ${d.tp.trim()}`, tone: 'tp' });
  }
  return out;
}

/** 매도 쪽 명령 — 전량이면 청산, 아니면 수량만큼 줄이기(둘 다 보유 로트 대상). */
export function sellKind(d: Draft): OrderKind {
  return d.sellAll ? 'EXIT' : 'REDUCE';
}

export type Fields = { ok: true; kind: OrderKind; fields: OrderFields } | { ok: false; why: string };

/**
 * 호가 거리 확인(`confirm_deviation: true`)을 주문에 싣는가 — 스위치 하나(리드 10-18). 켬: T2 주문 문이 이 칸을 받고(NEW_ENTRY · ADD ·
 * REDUCE · EXIT · ORDER_MODIFY, true 만) 없으면 `DESK_ORDER_CONFIRM_REQUIRED` 로 거부하는 커밋(7cdf75626, ff-t3 병합 5be401b54).
 * 사람이 확인을 체크했을 때만 싣는다(체크 전에는 보내지 않음).
 */
export const SEND_CONFIRM_DEVIATION = true;

/**
 * 수량 칸 → 서버 칸. 주 = `qty`(정수), 금액 = `qty_basis: AMOUNT` + `amount`, 가용 % = `qty_basis: CASH_PCT` + `pct_bp`(숫자) — 금액 ·
 * % 일 때는 `qty` 를 싣지 않는다(서버 입구가 거부, 주 수는 서버가 받는 순간 정함).
 */
function quantityOf(d: Draft, sell: boolean): { ok: true; fields: OrderFields } | { ok: false; why: string } {
  if (d.basis === 'RISK_R') {
    // 서버 주문 문은 RISK_R 을 거부한다(f67950068) — 미리보기가 R 로 정한 주 수를 SHARES 로 보낸다.
    if (sell) return { ok: false, why: 'R 기준 수량은 매수에만 — 매도는 주 · 금액 · 매도 가능 수량 비율' };
    if (rBpOf(d.rText ?? '') === null) return { ok: false, why: R_TEXT_WHY };
    const q = d.riskQty ?? null;
    if (q === null || !/^\d+$/.test(q) || Number(q) <= 0) return { ok: false, why: 'R 로 정한 주 수를 서버가 아직 주지 않음 — 미리보기의 사유를 본다' };
    return { ok: true, fields: { qty: q } };
  }
  if (d.basis === 'AMOUNT') {
    if (!amountOk(d.market, d.amount)) return { ok: false, why: d.market === 'KR' ? '금액 — 0보다 큰 원 단위 정수' : '금액 — 0보다 큰 수, 소수 넷째 자리까지' };
    return { ok: true, fields: { qty_basis: 'AMOUNT', amount: d.amount.trim() } };
  }
  if (d.basis === 'CASH_PCT') {
    const bp = d.pctBp;
    if (bp === null || !Number.isInteger(bp) || bp < 1 || bp > 10000) return { ok: false, why: sell ? '매도 가능 수량의 몫 — 비율을 고른다' : '가용 현금의 몫 — 비율을 고른다' };
    return { ok: true, fields: { qty_basis: 'CASH_PCT', pct_bp: bp } };
  }
  if (positive(d.qty) === null || !/^\d+$/.test(d.qty.trim())) return { ok: false, why: sell ? '수량 — 1주 이상 정수(전량이면 청산)' : '수량 — 1주 이상 정수' };
  return { ok: true, fields: { qty: d.qty.trim() } };
}

/**
 * 칸 → 서버 주문 칸. 빈 칸 · 형식 · 손절선 필수 · 지정가 · 체결 조건을 보내기 전에 한 줄로 알린다(서버 입구가 같은 규칙을 다시
 * 거르고, 호가 단위 · 가격 범위 · 금액은 사전 검사가 거른다). `instrumentId` = 러너 종목 id(신규 매수만).
 */
export function fieldsOf(
  d: Draft,
  venue: OrderAccount['venue'],
  instrumentId: string | null,
  confirmHighValue: boolean,
  confirmDeviation = false,
  sendConfirmDeviation: boolean = SEND_CONFIRM_DEVIATION,
): Fields {
  const tif = d.tif;
  if (!tifChoices(venue, d.market).includes(tif)) return { ok: false, why: `${TIF_WORD[tif]} 조건은 이 거래처에서 받지 않음` };
  const limit = positive(d.limit);
  if (limit === null) return { ok: false, why: '지정가 — 0보다 큰 수를 적는다(시장가 주문은 없음)' };
  const base: OrderFields = {
    order_type: 'LIMIT',
    tif,
    limit_price: d.limit.trim(),
    ...(confirmHighValue ? { confirm_high_value: true } : {}),
    // 사람이 호가 거리 확인을 체크했을 때만, 그리고 서버 문이 이 칸을 받을 때만(스위치).
    ...(sendConfirmDeviation && confirmDeviation ? { confirm_deviation: true } : {}),
  };
  if (d.side === 'SELL' && d.sellAll) return { ok: true, kind: 'EXIT', fields: base };
  const q = quantityOf(d, d.side === 'SELL');
  if (!q.ok) return q;
  if (d.side === 'BUY' && d.add) {
    // 추가 매수(ADD) — 대상은 고른 보유 로트(종목은 로트가 가진다). 손절 · 익절 · 관리 방식은 그 로트의 것이라 싣지 않는다.
    return { ok: true, kind: 'ADD', fields: { ...q.fields, ...base } };
  }
  if (d.side === 'BUY') {
    if (instrumentId === null) return { ok: false, why: '러너 종목 표에 이 종목이 없어 신규 매수 대상이 아님' };
    if (positive(d.stop) === null) return { ok: false, why: '손절선 — 신규 매수에는 손절선이 반드시 있어야 한다' };
    const tp = d.tp.trim();
    if (tp !== '' && positive(tp) === null) return { ok: false, why: '익절선 — 0보다 큰 수(비우면 없음)' };
    // U9: 익절선은 진입 지정가보다 위(러너 TP_NOT_ABOVE_ENTRY).
    if (tp !== '' && Number(tp) <= limit) return { ok: false, why: `익절선이 지정가(${d.limit.trim()}) 이하 — 러너가 거부(익절선은 진입가보다 위)` };
    return {
      ok: true,
      kind: 'NEW_ENTRY',
      fields: {
        instrument_id: instrumentId,
        side: 'BUY',
        ...q.fields,
        stop_line: d.stop.trim(),
        ...(tp !== '' ? { tp_line: tp } : {}),
        ...(d.playbook !== 'none' ? { playbook: d.playbook } : {}),
        ...base,
      },
    };
  }
  // 줄이기 = 일부만(리드 10-18, sell_slot 4e02a8961): 100 % 는 '전부 매도'(청산)로 — 줄이기 100 % 는 수량이 문 앞에서 먼저 정해진다.
  if (d.basis === 'CASH_PCT' && (d.pctBp ?? 0) >= 10000) return { ok: false, why: SELL_ALL_HINT };
  return { ok: true, kind: 'REDUCE', fields: { ...q.fields, ...base } };
}

/** 전부 팔기는 청산 — 줄이기에 전량을 실으려 할 때의 한 줄. */
export const SELL_ALL_HINT = "전부 팔기는 '전부 매도'(청산 — 판단 순간의 로트 전부) — 줄이기는 일부만";

/** 고액 재확인 기준(정민님 D7 가 — 1억 원). */
export const HIGH_VALUE_KRW = 100_000_000;

/**
 * 실거래 주문의 금액 재확인이 필요한가(D7 가). 국장: 주 수 = 수량 × 지정가(화면 표시용 곱 — 사이징이 아니다), 금액 = 적은 금액
 * (서버가 그 안에서 정수 주로 내림 — 그보다 크지 않음), 가용 % = 서버 미리보기의 `notional`(이 칸 그대로의 답일 때만 — 없으면 늘).
 * 1억 원 이상이면 재확인. 미장(달러 — 원화 환산은 서버 몫)과 금액을 모르는 주문은 늘 재확인한다. 서버 주문 문은 받는 순간 다시
 * 정하고, 토스 거래처는 이 확인 칸(`confirm_high_value`) 없이 고액 주문을 받지 않는다.
 */
export function needsAmountConfirm(lane: OrderAccount['lane'], d: Draft, previewNotional: string | null = null): boolean {
  if (lane !== 'LIVE') return false;
  if (d.market !== 'KR') return true;
  if (d.side === 'SELL' && d.sellAll) return true;
  const limit = positive(d.limit);
  if (d.basis === 'SHARES') {
    const qty = positive(d.qty);
    return qty === null || limit === null || qty * limit >= HIGH_VALUE_KRW;
  }
  if (d.basis === 'AMOUNT') {
    const amount = positive(d.amount);
    return amount === null || amount >= HIGH_VALUE_KRW;
  }
  const notional = previewNotional === null ? null : positive(previewNotional);
  return notional === null || notional >= HIGH_VALUE_KRW;
}

export const LANE_NOTE: Record<OrderAccount['lane'], string> = {
  SHADOW: 'Shadow(반사실) 체결 규칙 · 실전송 없음',
  PAPER: '모의(KIS) 서버로 전송 · 실거래 아님',
  LIVE: '실거래(토스) — 실제 계좌로 전송',
};

export const VENUE_WORD: Record<OrderAccount['venue'], string> = { SHADOW: 'Shadow', KIS_PAPER: '모의 KIS', TOSS: '실거래 토스' };

/**
 * 정정의 금액 재확인(D7, 리드 10-15) — 원래 금액을 확인한 것이지 새 금액이 아니다: 실거래 계좌에서 새 전체 수량 × 새(또는 그대로인)
 * 지정가가 1억 원 이상이거나, 화면이 원화 금액을 정하지 못하면(미장 · 값 없음) 한 번 더.
 */
export function modifyNeedsAmountConfirm(
  lane: OrderAccount['lane'],
  market: Market,
  order: { qty: string | null; limit_price: string | null },
  fields: { qty?: string; limit_price?: string },
): boolean {
  if (lane !== 'LIVE') return false;
  if (market !== 'KR') return true;
  const qty = Number(fields.qty ?? order.qty);
  const price = Number(fields.limit_price ?? order.limit_price);
  if (!(qty > 0) || !(price > 0)) return true;
  return qty * price >= HIGH_VALUE_KRW;
}

/** 걸린 지정가 매도와 브로커 백업 손절(안전 감사 5, 리드 10-15) — 확정 전과 영수증에 같은 문장. */
export const RESTING_SELL_NOTE = '이 지정가 매도가 걸려 있는 동안 브로커 백업 손절은 그만큼 줄어든다';

/**
 * 그 문장을 보일 주문인가 — 실거래 계좌의 매도(줄이기 · 청산, 모두 지정가). 증권사는 걸린 매도 수량만큼 백업 손절을 줄인다(백업
 * 손절은 실거래 집행에만 있다 — Shadow · 모의에는 없음).
 */
export function restingSellNote(lane: OrderAccount['lane'] | null, d: Pick<Draft, 'side'>): boolean {
  return lane === 'LIVE' && d.side === 'SELL';
}

// ── 호가 단위 한 칸 — 서버 `tick.prev` · `tick.next`(5be401b54)만 쓴다(화면에 호가 단위 표 · 산술을 두지 않는다) ──

/** 10진 문자열 → (정수, 자릿수). 형식이 아니면 null. */
function scaled(text: string): { v: bigint; d: number } | null {
  const t = text.trim();
  if (!DECIMAL.test(t)) return null;
  const [w, f = ''] = t.split('.');
  return { v: BigInt(`${w}${f}`), d: f.length };
}

/** 두 10진 문자열이 같은 값인가(끝 0 · 자릿수 무관) — 서버 답이 지금 칸의 가격에 대한 것인지 견줄 때만. */
export function sameDecimal(a: string, b: string): boolean {
  const x = scaled(a);
  const y = scaled(b);
  if (!x || !y) return false;
  const d = Math.max(x.d, y.d);
  return x.v * 10n ** BigInt(d - x.d) === y.v * 10n ** BigInt(d - y.d);
}

/**
 * 지정가를 호가 한 칸 옮긴 값 — 서버가 지금 가격에 대해 준 `tick.prev` · `tick.next` 그대로(구간 경계도 서버가 그 구간의 단위로).
 * 가장 낮은 호가의 내리기 등 서버가 값을 주지 않으면 null(그 사유는 `prev_blank_reason` · `next_blank_reason`).
 */
export function tickStep(tick: Pick<PreviewTick, 'prev' | 'next'>, dir: 1 | -1): string | null {
  return dir > 0 ? tick.next : tick.prev;
}

// ── 줄 기반 주문 창(T2 계약 10-19) — NEW_ENTRY · ADD 의 차수 · 손절 줄 · 익절 줄 · 무효, LOT_LINES 의 줄 바꾸기 ──

/** 줄 하나(가격 · 수량 글). */
export interface LineText {
  price: string;
  qty: string;
}

const wholeQty = (t: string): number | null => (/^\d+$/.test(t.trim()) && Number(t) > 0 ? Number(t) : null);
const cleanLine = (l: LineText) => ({ price: l.price.replace(/,/g, '').trim(), qty: l.qty.replace(/,/g, '').trim() });

/** 줄 목록의 형식 — 가격 > 0, 수량 1주 이상 정수. 아니면 그 줄의 말. */
function linesOk(lines: readonly LineText[], word: string): string | null {
  for (const [i, l] of lines.entries()) {
    const c = cleanLine(l);
    if (positive(c.price) === null) return `${word}${lines.length > 1 ? i + 1 : ''} 가격 — 0보다 큰 수`.trim();
    if (wholeQty(c.qty) === null) return `${word}${lines.length > 1 ? i + 1 : ''} 수량 — 1주 이상 정수`;
  }
  return null;
}

const sumQty = (lines: readonly LineText[]) => lines.reduce((n, l) => n + (wholeQty(cleanLine(l).qty) ?? 0), 0);

/**
 * 지금 서버의 옛 한 주문 꼴로 보낼 수 있는 매수인가 — 한 차수 · (신규면) 손절 한 줄(수량 = 차수) · 익절 0–1 줄(수량 = 차수) · 무효 없음.
 * 그렇다면 `limit_price` + `qty` + `stop_line` + `tp_line`(옛 칸 — 새 서버도 한 차수로 받음), 아니면 줄 칸(`legs` · `stop_lines` …).
 */
export function simpleBuy(p: { add: boolean; legs: readonly LineText[]; stops: readonly LineText[]; tps: readonly LineText[]; invalidation: string | null }): boolean {
  if (p.legs.length !== 1) return false;
  if (p.add) return true;
  const total = sumQty(p.legs);
  if (p.stops.length !== 1 || sumQty(p.stops) !== total) return false;
  if (p.tps.length > 1 || (p.tps.length === 1 && sumQty(p.tps) !== total)) return false;
  return p.invalidation === null;
}

/**
 * 줄 기반 매수의 칸(NEW_ENTRY · ADD). 화면은 형식과 계약의 단순한 줄 규칙만 먼저 말하고(차수 엄격히 내려감 · 손절 수량 합 = 차수 합 ·
 * 익절 합 ≤ 합계 · 관리 로트는 손절 한 줄), 호가 단위 · 무효 범위 · 손절보다 위 같은 나머지는 서버 문이 거른다(거부 코드로 답함).
 */
export function lineBuyFieldsOf(p: {
  market: Market;
  venue: OrderAccount['venue'];
  tif: Tif;
  instrumentId: string | null;
  add: boolean;
  legs: readonly LineText[];
  stops: readonly LineText[];
  tps: readonly LineText[];
  invalidation: string | null;
  playbook: HumanPlaybook;
  confirmHighValue: boolean;
  confirmDeviation: boolean;
}): Fields {
  if (!tifChoices(p.venue, p.market).includes(p.tif)) return { ok: false, why: `${TIF_WORD[p.tif]} 조건은 이 거래처에서 받지 않음` };
  if (p.legs.length < 1 || p.legs.length > 5) return { ok: false, why: '차수 1–5' };
  const legBad = linesOk(p.legs, '');
  if (legBad) return { ok: false, why: `차수 ${legBad.replace(/^ /, '')}` };
  const legs = p.legs.map(cleanLine);
  for (let i = 1; i < legs.length; i += 1) if (Number(legs[i].price) >= Number(legs[i - 1].price)) return { ok: false, why: '차수는 내려가게' };
  const base: OrderFields = {
    order_type: 'LIMIT',
    tif: p.tif,
    legs,
    ...(p.confirmHighValue ? { confirm_high_value: true } : {}),
    ...(SEND_CONFIRM_DEVIATION && p.confirmDeviation ? { confirm_deviation: true } : {}),
  };
  if (p.add) return { ok: true, kind: 'ADD', fields: base };
  if (p.instrumentId === null) return { ok: false, why: '러너 종목 표에 이 종목이 없어 신규 매수 대상이 아님' };
  if (p.stops.length < 1 || p.stops.length > 3) return { ok: false, why: '손절 1–3 줄' };
  const stopBad = linesOk(p.stops, '손절');
  if (stopBad) return { ok: false, why: stopBad };
  if (sumQty(p.stops) !== sumQty(p.legs)) return { ok: false, why: '손절 수량 합 = 매수 합계' };
  if (p.playbook !== 'none' && p.stops.length > 1) return { ok: false, why: '관리(눌림목 · 돌파) 로트는 손절 한 줄' };
  if (p.tps.length > 3) return { ok: false, why: '익절 0–3 줄' };
  const tpBad = linesOk(p.tps, '익절');
  if (tpBad) return { ok: false, why: tpBad };
  if (sumQty(p.tps) > sumQty(p.legs)) return { ok: false, why: '익절 수량 합 ≤ 매수 합계' };
  const inval = p.invalidation === null ? null : p.invalidation.replace(/,/g, '').trim();
  if (inval !== null && positive(inval) === null) return { ok: false, why: '무효 가격 — 0보다 큰 수' };
  return {
    ok: true,
    kind: 'NEW_ENTRY',
    fields: {
      instrument_id: p.instrumentId,
      side: 'BUY',
      ...base,
      stop_lines: p.stops.map(cleanLine),
      ...(p.tps.length ? { tp_lines: p.tps.map(cleanLine) } : {}),
      ...(inval !== null ? { invalidation_line: inval } : {}),
      ...(p.playbook !== 'none' ? { playbook: p.playbook } : {}),
    },
  };
}

/**
 * LOT_LINES 의 칸 — 바뀐 블록만(손절 줄 바꿈 · 익절 줄 바꿈[[] = 모두 지움] · 무효 가격 또는 `NONE`). 줄 수량 합 = 로트 줄 수량, 주당
 * 올리기만은 서버 문이 거른다.
 */
export function lotLinesFieldsOf(p: { stops: readonly LineText[] | null; tps: readonly LineText[] | null; invalidation: string | null | undefined; lineQty: number }): { ok: true; fields: OrderFields } | { ok: false; why: string } {
  const fields: OrderFields = {};
  if (p.stops !== null) {
    if (p.stops.length < 1 || p.stops.length > 3) return { ok: false, why: '손절 1–3 줄' };
    const bad = linesOk(p.stops, '손절');
    if (bad) return { ok: false, why: bad };
    if (sumQty(p.stops) !== p.lineQty) return { ok: false, why: `손절 수량 합 = 보유 ${p.lineQty}주` };
    fields.stop_lines = p.stops.map(cleanLine);
  }
  if (p.tps !== null) {
    if (p.tps.length > 3) return { ok: false, why: '익절 0–3 줄' };
    const bad = linesOk(p.tps, '익절');
    if (bad) return { ok: false, why: bad };
    if (sumQty(p.tps) > p.lineQty) return { ok: false, why: `익절 수량 합 ≤ 보유 ${p.lineQty}주` };
    fields.tp_lines = p.tps.map(cleanLine);
  }
  if (p.invalidation !== undefined) {
    const v = p.invalidation === null ? 'NONE' : p.invalidation.replace(/,/g, '').trim();
    if (v !== 'NONE' && positive(v) === null) return { ok: false, why: '무효 가격 — 0보다 큰 수' };
    fields.invalidation_line = v;
  }
  if (!Object.keys(fields).length) return { ok: false, why: '바꾼 줄 없음' };
  return { ok: true, fields };
}

/** 실거래 금액 확인(줄 기반) — 미장은 늘, 국장은 차수 금액 합이 1억 원 이상이거나 읽지 못하면(옛 규칙과 같은 문턱). */
export function needsAmountConfirmLines(lane: OrderAccount['lane'], market: Market, legs: readonly LineText[]): boolean {
  if (lane !== 'LIVE') return false;
  if (market !== 'KR') return true;
  let sum = 0;
  for (const l of legs) {
    const c = cleanLine(l);
    const p = positive(c.price);
    const q = wholeQty(c.qty);
    if (p === null || q === null) return true;
    sum += p * q;
  }
  return sum >= HIGH_VALUE_KRW;
}
