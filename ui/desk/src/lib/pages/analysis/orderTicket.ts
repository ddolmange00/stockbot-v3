/**
 * 주문 창(STAGE-BOUNDARIES §9-6 · P-15) — 칸을 서버 주문 칸으로 옮기는 규칙. 화면은 계산하지 않는다: 호가 단위 · 가격 범위 · 수수료 ·
 * 매수가능 · 매도가능은 서버 미리보기의 것이고(아직 없음 — 칸에 그 사유), 여기서는 칸의 형식과 서버 입구가 다시 거를 규칙
 * (신규 매수의 손절선 · 지정가에만 가격 · 거래처가 받는 체결 조건)을 보내기 전에 미리 알려 줄 뿐이다.
 */
import type { OrderAccount, OrderFields, OrderKind } from '../../data/commands';
import type { OrderLine } from './CandleChart.svelte';

export type Side = 'BUY' | 'SELL';
export type OrderType = 'MARKET' | 'LIMIT';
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
  type: OrderType;
  qty: string;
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

/** 거래처가 받는 체결 조건(서버 execution.rs: KIS 모의 · Shadow = 당일만, 토스 = 당일 · 시가(국장) · 종가(미장 지정가)). */
export function tifChoices(venue: OrderAccount['venue'], market: Market, type: OrderType): Tif[] {
  if (venue !== 'TOSS') return ['DAY'];
  const out: Tif[] = ['DAY'];
  if (market === 'KR') out.push('OPG');
  if (market === 'US' && type === 'LIMIT') out.push('CLS');
  return out;
}

export const TIF_WORD: Record<Tif, string> = { DAY: '당일', OPG: '시가 단일가', CLS: '종가(장 마감)' };

function positive(text: string): number | null {
  const t = text.trim();
  if (!DECIMAL.test(t)) return null;
  const n = Number(t);
  return n > 0 ? n : null;
}

/** 차트에 그릴 선 — 지정가(지정가 주문), 손절 · 익절(매수). 형식이 맞지 않는 칸은 선을 긋지 않는다. */
export function linesOf(d: Draft): OrderLine[] {
  const out: OrderLine[] = [];
  const limit = positive(d.limit);
  if (d.type === 'LIMIT' && limit !== null) out.push({ key: 'limit', price: limit, title: `지정가 ${d.limit.trim()}`, tone: 'limit' });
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
 * 칸 → 서버 주문 칸. 빈 칸 · 형식 · 손절선 필수 · 지정가 가격 · 체결 조건을 보내기 전에 한 줄로 알린다(서버 입구가 같은 규칙을 다시
 * 거르고, 호가 단위 · 가격 범위 · 금액은 사전 검사가 거른다). `instrumentId` = 러너 종목 id(신규 매수만).
 */
export function fieldsOf(d: Draft, venue: OrderAccount['venue'], instrumentId: string | null, confirmHighValue: boolean): Fields {
  const order_type = d.type;
  const tif = d.tif;
  if (!tifChoices(venue, d.market, d.type).includes(tif)) return { ok: false, why: `${TIF_WORD[tif]} 조건은 이 거래처 · 주문 방식에서 받지 않음` };
  const limit = d.type === 'LIMIT' ? positive(d.limit) : null;
  if (d.type === 'LIMIT' && limit === null) return { ok: false, why: '지정가 — 0보다 큰 수를 적는다' };
  const base: OrderFields = { order_type, tif, ...(d.type === 'LIMIT' ? { limit_price: d.limit.trim() } : {}), ...(confirmHighValue ? { confirm_high_value: true } : {}) };
  if (d.side === 'BUY' && d.add) {
    // 추가 매수(ADD) — 대상은 고른 보유 로트(종목은 로트가 가진다). 손절 · 익절 · 관리 방식은 그 로트의 것이라 싣지 않는다.
    if (positive(d.qty) === null || !/^\d+$/.test(d.qty.trim())) return { ok: false, why: '수량 — 1주 이상 정수' };
    return { ok: true, kind: 'ADD', fields: { qty: d.qty.trim(), ...base } };
  }
  if (d.side === 'BUY') {
    if (instrumentId === null) return { ok: false, why: '러너 종목 표에 이 종목이 없어 신규 매수 대상이 아님' };
    if (positive(d.qty) === null || !/^\d+$/.test(d.qty.trim())) return { ok: false, why: '수량 — 1주 이상 정수' };
    if (positive(d.stop) === null) return { ok: false, why: '손절선 — 신규 매수에는 손절선이 반드시 있어야 한다' };
    const tp = d.tp.trim();
    if (tp !== '' && positive(tp) === null) return { ok: false, why: '익절선 — 0보다 큰 수(비우면 없음)' };
    // U9: 익절선은 진입 지정가보다 위(러너 TP_NOT_ABOVE_ENTRY) — 시장가는 러너가 최대 체결가로 판단한다.
    if (tp !== '' && limit !== null && Number(tp) <= limit) return { ok: false, why: `익절선이 지정가(${d.limit.trim()}) 이하 — 러너가 거부(익절선은 진입가보다 위)` };
    return {
      ok: true,
      kind: 'NEW_ENTRY',
      fields: {
        instrument_id: instrumentId,
        side: 'BUY',
        qty: d.qty.trim(),
        stop_line: d.stop.trim(),
        ...(tp !== '' ? { tp_line: tp } : {}),
        ...(d.playbook !== 'none' ? { playbook: d.playbook } : {}),
        ...base,
      },
    };
  }
  if (d.sellAll) return { ok: true, kind: 'EXIT', fields: base };
  if (positive(d.qty) === null || !/^\d+$/.test(d.qty.trim())) return { ok: false, why: '수량 — 1주 이상 정수(전량이면 청산)' };
  return { ok: true, kind: 'REDUCE', fields: { qty: d.qty.trim(), ...base } };
}

/** 고액 재확인 기준(정민님 D7 가 — 1억 원). */
export const HIGH_VALUE_KRW = 100_000_000;

/**
 * 실거래 주문의 금액 재확인이 필요한가(D7 가). 국장 지정가 = 수량 × 지정가가 1억 원 이상일 때(화면 표시용 곱 — 사이징이 아니다).
 * 시장가 · 미장(달러 — 원화 환산은 서버 미리보기 몫)은 금액을 화면이 정하지 못하므로 늘 재확인한다.
 */
export function needsAmountConfirm(lane: OrderAccount['lane'], d: Draft): boolean {
  if (lane !== 'LIVE') return false;
  if (d.market !== 'KR' || d.type !== 'LIMIT') return true;
  const qty = positive(d.qty);
  const limit = positive(d.limit);
  return qty === null || limit === null || qty * limit >= HIGH_VALUE_KRW;
}

export const LANE_NOTE: Record<OrderAccount['lane'], string> = {
  SHADOW: 'Shadow(반사실) 체결 규칙 · 실전송 없음',
  PAPER: '모의(KIS) 서버로 전송 · 실거래 아님',
  LIVE: '실거래(토스) — 실제 계좌로 전송',
};

export const VENUE_WORD: Record<OrderAccount['venue'], string> = { SHADOW: 'Shadow', KIS_PAPER: '모의 KIS', TOSS: '실거래 토스' };

/**
 * 추가 매수를 러너가 거부할 것이 칸에서 이미 보이면 그 한 줄(§9-3 사람 ADD 안전선 — 판정은 러너): 지정가가 평단 이하(수익 중에만,
 * 물타기 금지) · 지금 손절 이하. 시장가는 러너가 그때의 매수 1호가로 판단하고, 1R 초과는 러너가 먼저 올릴 손절가와 함께 거부한다.
 */
export function addRuleWhy(d: Draft, lot: { avg_price: string; stop: string | null } | null): string | null {
  if (!(d.side === 'BUY' && d.add) || d.type !== 'LIMIT' || !lot) return null;
  const limit = positive(d.limit);
  if (limit === null) return null;
  if (limit <= Number(lot.avg_price)) return `지정가가 평단(${lot.avg_price}) 이하 — 추가 매수는 수익 중에만(물타기 금지 — 러너가 거부)`;
  if (lot.stop !== null && limit <= Number(lot.stop)) return `지정가가 지금 손절(${lot.stop}) 이하 — 러너가 거부`;
  return null;
}

/** 원 가격 정수(`Fixed` raw) → 시장 자릿수의 10진 문자열(뒤 0 은 뗀다). */
function rawDecimal(raw: string, scale: number): string {
  const digits = raw.replace(/^0+(?=\d)/, '');
  if (scale === 0) return digits;
  const padded = digits.padStart(scale + 1, '0');
  const whole = padded.slice(0, -scale).replace(/^0+(?=\d)/, '');
  const frac = padded.slice(-scale).replace(/0+$/, '');
  return frac ? `${whole}.${frac}` : whole;
}

/**
 * 추가 매수가 그 로트의 고정 1R 을 넘어 거부된 원인(de `ADD_REFUSED: RISK_BUDGET: the stop S must rise to R or above first - …`,
 * 가격은 로트 가격 자릿수의 원 정수 — 국장 0 · 미장 4)에서 먼저 올려야 할 손절가 R 을 10진 문자열로. 그 문장이 아니거나 R 이
 * 없으면(`-`) null. 화면은 이 값으로 손절 올림 제안만 만든다 — 보내는 것은 사람.
 */
export function requiredStopOf(cause: string, market: Market): string | null {
  const m = /^ADD_REFUSED: RISK_BUDGET: the stop \S+ must rise to (\d+) or above first\b/.exec(cause);
  return m ? rawDecimal(m[1], market === 'KR' ? 0 : 4) : null;
}

/**
 * 지정가가 오늘 가격 제한폭 밖이면 그 한 줄 — 러너 · 사전 검사가 거부한다(de `LIMIT_ABOVE_UPPER_LIMIT` · `LIMIT_BELOW_LOWER_LIMIT`).
 * 제한폭을 모르면(미장 · 기준가 미정 — 미리보기 `band` 없음) 말하지 않는다.
 */
export function bandWhy(type: OrderType, limitText: string, band: { upper: string; lower: string } | null): string | null {
  if (type !== 'LIMIT' || !band) return null;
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
 * 그 문장을 보일 주문인가 — 실거래 계좌의 지정가 매도(줄이기 · 청산). 증권사는 걸린 매도 수량만큼 백업 손절을 줄인다(백업 손절은
 * 실거래 집행에만 있다 — Shadow · 모의에는 없음).
 */
export function restingSellNote(lane: OrderAccount['lane'] | null, d: Pick<Draft, 'side' | 'type'>): boolean {
  return lane === 'LIVE' && d.side === 'SELL' && d.type === 'LIMIT';
}
