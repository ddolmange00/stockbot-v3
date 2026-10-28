/**
 * 주문 · 체결 기록을 사람이 읽는 줄로 — 러너 계좌 모델(`ui.runtime_account.v1`)의 주문 행 그대로, 값은 만들지 않는다.
 * - 목적 = 서버가 실은 편입 여부(`adopted`) · 러너 의도 id 의 목적 칸(`…#<계좌>:<목적>:<ns>`) · 계획 목적(`purpose`) — 서버가 말하지
 *   않은 목적은 만들지 않는다(빈칸). 매도 · 편입 매수는 신규 진입이 아니다([`purposeOf`]). 코드 그대로 glossary 로 옮긴다.
 * - 체결 = 집행 장부의 체결 행. 그 행이 없는 체결 주문(증권사 일별 주문 조회로만 체결을 안 주문)은 주문 행의 체결 수량으로 보이고,
 *   체결가가 없는 까닭을 그 수와 함께 한 줄로 적는다.
 */
import type { BookRow, UnexecutedOrders } from '../../data/runtime';

/** 증권사 직접 거래를 러너 장부에 편입한 매도의 의도 id 머리(`stockctl paper adopt` — `adopt-sell:<증권사 주문번호>#<계좌>`). */
const ADOPTED_SELL_PREFIX = 'adopt-sell:';

/**
 * 주문의 목적 코드(glossary `orderPurpose`).
 * 1. 편입 주문(서버 `adopted` = 러너 요청에 증권사 기록이 붙은 주문 — `stockctl paper adopt`, 또는 `adopt-sell:…` id) → 매도 `ADOPTED_SELL`,
 *    매수 `ADOPTED_BUY` — 장부에 들인 증권사 직접 거래라 신규 진입이 아니다(2026-10-27 편입 매수가 신규 진입으로 보임).
 * 2. 의도 id 의 목적 칸(`…#계좌:목적:ns`) — 가장 자세한 러너 코드.
 * 3. 서버가 실은 계획 목적(`purpose` = 러너 요청 `$.plan.purpose`: `ADD` · `REDUCE` · `EXIT` · `PROTECTIVE_EXIT`) — 편입이 아니라고 서버가
 *    말한(`adopted === false`) 매수 쪽 `ADD` 만 신규 진입.
 * 그 밖(계획 목적 · 편입 여부를 읽지 못함, 매도의 `ADD`)은 null('—') — id 모양으로 신규 진입을 짐작하지 않는다.
 */
export function purposeOf(
  intentId: string | null,
  side: string | null = null,
  planPurpose: string | null = null,
  adopted: boolean | null = null,
): string | null {
  if (intentId?.startsWith(ADOPTED_SELL_PREFIX)) return 'ADOPTED_SELL';
  if (adopted === true) return side === 'SELL' ? 'ADOPTED_SELL' : side === 'BUY' ? 'ADOPTED_BUY' : null;
  const m = intentId ? /#[^:#]+:([A-Z][A-Z0-9_]*):\d+$/.exec(intentId) : null;
  if (m?.[1]) return m[1];
  if (planPurpose !== null && planPurpose !== 'ADD') return planPurpose;
  if (side === 'SELL') return null;
  return planPurpose === 'ADD' && adopted === false ? 'ENTRY' : null;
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
  /** execd 장부에 이 주문의 체결 행이 있는지(서버 `has_fill_row`) — 모르면 null. */
  hasFillRow: boolean | null;
}

export function orderLine(row: BookRow, i: number): OrderLine {
  const name = str(row, 'name') ?? str(row, 'symbol') ?? str(row, 'instrument_id') ?? '—';
  return {
    key: str(row, 'order_id') ?? str(row, 'intent_id') ?? `row${i}`,
    at: str(row, 'updated_at') ?? str(row, 'submitted_at') ?? str(row, 'created_at'),
    name,
    symbol: str(row, 'symbol'),
    side: str(row, 'side'),
    purpose: purposeOf(str(row, 'intent_id'), str(row, 'side'), str(row, 'purpose'), typeof row.adopted === 'boolean' ? row.adopted : null),
    qty: str(row, 'qty'),
    filled: str(row, 'filled_qty') ?? str(row, 'filled'),
    kind: str(row, 'order_kind'),
    limit: str(row, 'limit_price'),
    state: str(row, 'state'),
    brokerOrderId: str(row, 'broker_order_id'),
    intentId: str(row, 'intent_id'),
    hasFillRow: typeof row.has_fill_row === 'boolean' ? row.has_fill_row : null,
  };
}

const positive = (v: string | null) => v !== null && /[1-9]/.test(v) && !v.startsWith('-');

/** 체결 수량이 있는 주문(체결 · 부분 체결 뒤 취소 포함) — 최근 먼저(서버 순서 그대로). */
export function filledOrders(orders: BookRow[]): OrderLine[] {
  return orders.map(orderLine).filter((o) => positive(o.filled));
}

/**
 * 체결 없이 끝난 주문 한 줄(정민님 10-28 "매수 0 매도 0 이딴 게 체결기록에 왜 있노") — 서버가 이 주문들을 행으로 싣지 않고 상태별
 * 수(`unexecuted_orders`)로 싣는다. "체결 없이 끝난 주문 251건 · 거부 244 · 취소 7", 가장 늦은 것의 시각은 따로. 없으면 null.
 */
export function unexecutedLine(
  rows: readonly UnexecutedOrders[] | null,
  stateWord: (state: string) => string,
): { text: string; lastAt: string | null } | null {
  if (rows === null || rows.length === 0) return null;
  const total = rows.reduce((sum, r) => sum + r.count, 0);
  const parts = rows.map((r) => `${stateWord(r.state)} ${r.count.toLocaleString('ko-KR')}`);
  const lastAt = rows.map((r) => r.last_at).filter((at): at is string => at !== null).sort().at(-1) ?? null;
  return { text: `체결 없이 끝난 주문 ${total.toLocaleString('ko-KR')}건 · ${parts.join(' · ')}`, lastAt };
}

/**
 * 체결 행이 없는 체결 주문 — 서버가 장부에서 읽은 `has_fill_row` 가 false 인 것만. 화면의 체결 목록(최근 100건)과 맞추지 않는다:
 * 그 목록 밖으로 밀린 체결의 주문을 "체결 행 없음"으로 잘못 말했다(10-28 국장 5건). 모르면(null) 그렇다고 말하지 않는다.
 */
export function ordersWithoutFillRows(filled: OrderLine[]): OrderLine[] {
  return filled.filter((o) => o.hasFillRow === false);
}
