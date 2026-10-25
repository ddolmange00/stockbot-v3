/**
 * 주문 · 체결 기록을 사람이 읽는 줄로 — 러너 계좌 모델(`ui.runtime_account.v1`)의 주문 행 그대로, 값은 만들지 않는다.
 * - 목적 = 러너 의도 id 의 목적 칸(`…#<계좌>:<목적>:<ns>`), 없으면 서버가 실은 계획 목적(`purpose`), 매수면 신규 진입 — 매도는
 *   신규 진입이 아니다([`purposeOf`]). 코드 그대로 glossary 로 옮긴다.
 * - 체결 = 집행 장부의 체결 행. 그 행이 없는 체결 주문(증권사 일별 주문 조회로만 체결을 안 주문)은 주문 행의 체결 수량으로 보이고,
 *   체결가가 없는 까닭을 그 수와 함께 한 줄로 적는다.
 */
import type { BookRow, FillRow } from '../../data/runtime';

/** 증권사 직접 거래를 러너 장부에 편입한 매도의 의도 id 머리(`stockctl paper adopt` — `adopt-sell:<증권사 주문번호>#<계좌>`). */
const ADOPTED_SELL_PREFIX = 'adopt-sell:';

/**
 * 주문의 목적 코드(glossary `orderPurpose`).
 * 1. 편입 매도(`adopt-sell:…`) → `ADOPTED_SELL`.
 * 2. 의도 id 의 목적 칸(`…#계좌:목적:ns`) — 가장 자세한 러너 코드.
 * 3. 서버가 실은 계획 목적(`purpose` = 러너 요청 `$.plan.purpose`: `ADD` · `REDUCE` · `EXIT` · `PROTECTIVE_EXIT`) — 매수 쪽 `ADD` 는 신규 진입.
 * 매도는 신규 진입이 아니다 — 목적 칸도 계획 목적도 없는 매도는 null('—'). 매수(또는 쪽 모름)로 `#계좌` 로 끝나는 id 는 신규 진입.
 */
export function purposeOf(intentId: string | null, side: string | null = null, planPurpose: string | null = null): string | null {
  if (intentId?.startsWith(ADOPTED_SELL_PREFIX)) return 'ADOPTED_SELL';
  const m = intentId ? /#[^:#]+(?::([A-Z][A-Z0-9_]*):\d+)?$/.exec(intentId) : null;
  if (m?.[1]) return m[1];
  const exit = planPurpose !== null && planPurpose !== 'ADD' ? planPurpose : null;
  if (side === 'SELL') return exit;
  if (exit) return exit;
  if (m) return 'ENTRY';
  return planPurpose === 'ADD' ? 'ENTRY' : null;
}

const str = (row: BookRow, key: string): string | null => {
  const v = row[key];
  return typeof v === 'string' ? v : typeof v === 'number' ? String(v) : null;
};

export interface OrderLine {
  key: string;
  at: string | null;
  name: string;
  symbol: string | null;
  side: string | null;
  purpose: string | null;
  qty: string | null;
  filled: string | null;
  kind: string | null;
  limit: string | null;
  state: string | null;
  brokerOrderId: string | null;
  intentId: string | null;
}

export function orderLine(row: BookRow, i: number): OrderLine {
  const name = str(row, 'name') ?? str(row, 'symbol') ?? str(row, 'instrument_id') ?? '—';
  return {
    key: str(row, 'order_id') ?? str(row, 'intent_id') ?? `row${i}`,
    at: str(row, 'updated_at') ?? str(row, 'submitted_at') ?? str(row, 'created_at'),
    name,
    symbol: str(row, 'symbol'),
    side: str(row, 'side'),
    purpose: purposeOf(str(row, 'intent_id'), str(row, 'side'), str(row, 'purpose')),
    qty: str(row, 'qty'),
    filled: str(row, 'filled_qty') ?? str(row, 'filled'),
    kind: str(row, 'order_kind'),
    limit: str(row, 'limit_price'),
    state: str(row, 'state'),
    brokerOrderId: str(row, 'broker_order_id'),
    intentId: str(row, 'intent_id'),
  };
}

const positive = (v: string | null) => v !== null && /[1-9]/.test(v) && !v.startsWith('-');

/** 체결 수량이 있는 주문(체결 · 부분 체결 뒤 취소 포함) — 최근 먼저(서버 순서 그대로). */
export function filledOrders(orders: BookRow[]): OrderLine[] {
  return orders.map(orderLine).filter((o) => positive(o.filled));
}

/** 체결 행이 없는 체결 주문 수 — 체결 행의 주문 id 와 맞춰 본다. */
export function ordersWithoutFillRows(filled: OrderLine[], fills: FillRow[]): OrderLine[] {
  const seen = new Set(fills.map((f) => f.order_id).filter((x): x is string => typeof x === 'string'));
  return filled.filter((o) => !seen.has(o.key));
}
