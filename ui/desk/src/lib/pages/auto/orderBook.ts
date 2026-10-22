/**
 * 주문 · 체결 기록을 사람이 읽는 줄로 — 러너 계좌 모델(`ui.runtime_account.v1`)의 주문 행 그대로, 값은 만들지 않는다.
 * - 목적 = 러너 의도 id 의 목적 칸(`…#<계좌>:<목적>:<ns>`, 없으면 신규 진입) — 코드 그대로 glossary 로 옮긴다.
 * - 체결 = 집행 장부의 체결 행. 그 행이 없는 체결 주문(증권사 일별 주문 조회로만 체결을 안 주문)은 주문 행의 체결 수량으로 보이고,
 *   체결가가 없는 까닭을 그 수와 함께 한 줄로 적는다.
 */
import type { BookRow, FillRow } from '../../data/runtime';

/** 의도 id 의 목적 칸 — `#계좌:목적:ns` 꼴이면 목적, `#계좌` 로 끝나면 신규 진입, 둘 다 아니면 null. */
export function purposeOf(intentId: string | null): string | null {
  if (!intentId) return null;
  const m = /#[^:#]+(?::([A-Z][A-Z0-9_]*):\d+)?$/.exec(intentId);
  if (!m) return null;
  return m[1] ?? 'ENTRY';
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
    purpose: purposeOf(str(row, 'intent_id')),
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
