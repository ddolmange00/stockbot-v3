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
 * 호가 거리 확인(`confirm_deviation: true`)을 주문에 싣는가 — 스위치 하나(리드 10-18). 지금 서버 주문 문(`OrderAsk`, `#[serde(deny_unknown_fields)]`)은
 * 이 칸을 모르고 모르는 칸이 있는 주문을 모두 거부하므로 꺼 둔다. 켜는 때 = T2 주문 문이 `confirm_deviation` 을 받고
 * `DESK_ORDER_CONFIRM_REQUIRED` 로 강제하는 커밋(T2.6 후속, RISK_R 병합 뒤)이 ff-t3 에 병합된 때 — 이 한 줄만 true 로 바꾼다.
 * 창 쪽 확인(체크 전에는 보내지 않음)은 스위치와 무관하게 늘 걸린다.
 */
export const SEND_CONFIRM_DEVIATION = false;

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

/**
 * 줄이기가 로트 전부를 주 수로 적었으면 그 한 줄(리드 10-18 — 전부 = 청산, 줄이기 = 일부). 로트 수량은 장부 값 그대로 견준다(판정은 러너).
 * 금액 · % 줄이기는 서버가 주 수를 정하므로 여기서 견주지 않는다(100 % 는 `fieldsOf` 가 막음).
 */
export function reduceWhy(d: Draft, lotQty: string | null): string | null {
  if (d.side !== 'SELL' || d.sellAll || d.basis !== 'SHARES' || lotQty === null) return null;
  const qty = positive(d.qty);
  const held = positive(lotQty);
  return qty !== null && held !== null && qty >= held ? SELL_ALL_HINT : null;
}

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
 * 추가 매수를 러너가 거부할 것이 칸에서 이미 보이면 그 한 줄(§9-3 사람 ADD — 판정은 러너): 지정가가 그 로트의 지금 손절(무효화선)
 * 이하(러너 `BELOW_INVALIDATION`). 평단 아래는 된다(정민님 교정 10-15 — 무효화선 위면 사람의 매수는 물타기 금지에 걸리지 않음).
 */
export function addRuleWhy(d: Draft, lot: { stop: string | null } | null): string | null {
  if (!(d.side === 'BUY' && d.add) || !lot) return null;
  const limit = positive(d.limit);
  if (limit === null) return null;
  if (lot.stop !== null && limit <= Number(lot.stop)) {
    return `지정가가 이 로트의 손절(무효화선 ${lot.stop}) 이하 — 무효화선 아래로는 더 사지 않는다(러너가 거부)`;
  }
  return null;
}

/**
 * 지정가가 오늘 가격 제한폭 밖이면 그 한 줄 — 러너 · 사전 검사가 거부한다(de `LIMIT_ABOVE_UPPER_LIMIT` · `LIMIT_BELOW_LOWER_LIMIT`).
 * 제한폭을 모르면(미장 · 기준가 미정 — 미리보기 `band` 없음) 말하지 않는다.
 */
export function bandWhy(limitText: string, band: { upper: string; lower: string } | null): string | null {
  if (!band) return null;
  const limit = positive(limitText);
  if (limit === null) return null;
  if (limit > Number(band.upper)) return `지정가가 오늘 상한가(${band.upper}) 위 — 러너가 거부`;
  if (limit < Number(band.lower)) return `지정가가 오늘 하한가(${band.lower}) 아래 — 러너가 거부`;
  return null;
}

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

/**
 * 신규 진입(같은 종목 두 번째 진입)도 그 종목 보유 로트의 지금 손절(무효화선) 이하면 러너가 거부한다(`BELOW_INVALIDATION`, 리드 10-15 —
 * 새 진입 자신의 손절선과 무관). 보유 로트가 없으면 말하지 않고, 여럿이면 가장 높은 손절과 비교한다.
 */
export function entryRuleWhy(d: Draft, lots: readonly { stop: string | null }[]): string | null {
  if (d.side !== 'BUY' || d.add) return null;
  const limit = positive(d.limit);
  if (limit === null) return null;
  const stops = lots.map((l) => l.stop).filter((s): s is string => s !== null && Number.isFinite(Number(s)));
  if (stops.length === 0) return null;
  const top = stops.reduce((a, b) => (Number(b) > Number(a) ? b : a));
  if (limit <= Number(top)) return `지정가가 보유 로트의 손절(무효화선 ${top}) 이하 — 무효화선 아래로는 더 사지 않는다(러너가 거부)`;
  return null;
}

// ── 호가 단위 한 칸 올리기 · 내리기 — 서버 호가 단위 표(`tick`)만 쓴다(화면에 호가 단위 표를 두지 않는다) ──

/** 10진 문자열 → (정수, 자릿수). 형식이 아니면 null. */
function scaled(text: string): { v: bigint; d: number } | null {
  const t = text.trim();
  if (!DECIMAL.test(t)) return null;
  const [w, f = ''] = t.split('.');
  return { v: BigInt(`${w}${f}`), d: f.length };
}

/** a ± b(10진 문자열, 정확한 정수 산술) — 끝 0 을 지운 글. 0 이하는 null. */
export function decimalStep(a: string, b: string, sign: 1 | -1): string | null {
  const x = scaled(a);
  const y = scaled(b);
  if (!x || !y) return null;
  const d = Math.max(x.d, y.d);
  const v = x.v * 10n ** BigInt(d - x.d) + BigInt(sign) * y.v * 10n ** BigInt(d - y.d);
  if (v <= 0n) return null;
  const s = v.toString().padStart(d + 1, '0');
  const whole = d === 0 ? s : s.slice(0, s.length - d);
  const frac = d === 0 ? '' : s.slice(s.length - d).replace(/0+$/, '');
  return frac ? `${whole}.${frac}` : whole;
}

/** 두 10진 문자열이 같은 값인가(끝 0 · 자릿수 무관). */
export function sameDecimal(a: string, b: string): boolean {
  const x = scaled(a);
  const y = scaled(b);
  if (!x || !y) return false;
  const d = Math.max(x.d, y.d);
  return x.v * 10n ** BigInt(d - x.d) === y.v * 10n ** BigInt(d - y.d);
}

/**
 * 지정가를 호가 한 칸 옮긴 값 — 서버가 지금 가격에 대해 준 `tick` 으로만. 호가 단위 밖이면 서버의 가까운 두 값(`down` · `up`).
 * 단위 위면 올리기 = 가격 + 그 가격의 호가 단위(구간 경계도 늘 맞음), 내리기 = 가격 − 그 호가 단위 — 아래 구간의 단위가 더 작은
 * 경계(국장 2천 · 5천 · 2만 · 5만 · 20만 · 50만 원, 미장 1달러)에서는 한 칸을 건너뛰므로 다음 답의 `tick` 으로 [`tickDownFix`] 가 고친다.
 */
export function tickStep(price: string, tick: PreviewTick, dir: 1 | -1): string | null {
  if (!tick.aligned) return dir > 0 ? tick.up : tick.down;
  return decimalStep(price, tick.size, dir);
}

/**
 * 내리기가 구간 경계를 건넜는지 — 내린 가격(`at`)의 서버 호가 단위가 출발 가격(`from`)의 단위보다 작으면 경계를 건넌 것이고, 바른
 * 한 칸 아래는 `from − at 의 단위`. 아니면 null(고칠 것 없음).
 */
export function tickDownFix(from: { price: string; size: string }, at: { price: string; tick: PreviewTick }): string | null {
  if (!at.tick.aligned) return null;
  const expected = decimalStep(from.price, from.size, -1);
  if (expected === null || !sameDecimal(expected, at.price)) return null;
  if (sameDecimal(at.tick.size, from.size)) return null;
  const smaller = decimalStep(from.size, at.tick.size, -1) !== null;
  return smaller ? decimalStep(from.price, at.tick.size, -1) : null;
}
