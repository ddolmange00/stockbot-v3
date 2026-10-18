/**
 * 주문 창의 미체결 주문(STAGE-BOUNDARIES §9-3 · 리드 10-15) — 고른 계좌 장부(`ui.runtime_account.v1` `open_orders`)의 이 종목 주문 행.
 * 행마다 서버가 러너 자신의 판독(de `control::human_orders` — 사람이 낸 주문인가 · 진행 중인가 · 취소가 진행 중인가 · 체결 수량 ·
 * 그 주문의 로트)을 싣는다. 화면은 판정하지 않는다: 취소 · 정정을 내놓는 행은 그 판독이 사람 주문 · 진행 중 · 취소 진행 아님인
 * 것뿐이고, 보낼 수 있나는 서버 계좌 줄(`ORDER_CANCEL` · `ORDER_MODIFY`)이 정한다. 정정 칸의 확인(새 전체 수량 > 체결 · 지정가는
 * 지정가 주문만 · 바뀐 것이 있음)은 러너 규칙을 보내기 전에 말해 주는 것일 뿐 — 러너와 서버 입구가 다시 거른다.
 */
import type { OrderFields } from '../../data/commands';
import { SEND_CONFIRM_DEVIATION } from './orderTicket';
import type { BookRow } from '../../data/runtime';

export interface WorkingOrder {
  intent_id: string;
  instrument_id: string;
  side: 'BUY' | 'SELL' | null;
  order_kind: 'MARKET' | 'LIMIT' | null;
  /** 주문 전체 수량(주). */
  qty: string | null;
  limit_price: string | null;
  /** 러너 장부의 주문 상태 코드(사전 말은 화면이). */
  state: string | null;
  /** 러너 판독 — 읽지 못했으면 null 이고 까닭은 `reading_why`. */
  human: boolean | null;
  working: boolean | null;
  cancelling: boolean | null;
  /** 지금까지 체결된 수량(주). */
  filled: string | null;
  /** 이 주문을 낸 로트(`<계좌>:<로트>`). */
  position_id: string | null;
  /** 사람의 익절 주문(U9) — 정정은 가격만(크기는 로트 전체), 취소는 익절선 해제. */
  take_profit: boolean | null;
  reading_why: string | null;
}

const READING_KEYS = ['human', 'working', 'cancelling', 'position_id', 'filled', 'take_profit'] as const;

const text = (row: BookRow, key: string): string | null => {
  const v = row[key];
  return typeof v === 'string' ? v : null;
};
const flag = (row: BookRow, key: string): boolean | null => {
  const v = row[key];
  return typeof v === 'boolean' ? v : null;
};

/** 장부 행 하나 → 미체결 주문. 주문 id · 종목 id 가 없는 행은 null(주문으로 부를 수 없다). */
export function workingOrderOf(row: BookRow): WorkingOrder | null {
  const intent = text(row, 'intent_id');
  const instrument = text(row, 'instrument_id');
  if (!intent || !instrument) return null;
  const side = text(row, 'side');
  const kind = text(row, 'order_kind');
  const human = flag(row, 'human');
  const why = READING_KEYS.map((k) => text(row, `${k}_blank_reason`)).find((x) => x !== null) ?? null;
  return {
    intent_id: intent,
    instrument_id: instrument,
    side: side === 'BUY' || side === 'SELL' ? side : null,
    order_kind: kind === 'MARKET' || kind === 'LIMIT' ? kind : null,
    qty: text(row, 'qty'),
    limit_price: text(row, 'limit_price'),
    state: text(row, 'state'),
    human,
    working: flag(row, 'working'),
    cancelling: flag(row, 'cancelling'),
    filled: text(row, 'filled'),
    position_id: text(row, 'position_id'),
    take_profit: flag(row, 'take_profit'),
    reading_why: human === null ? (why ?? '서버가 이 주문의 취소 · 정정 판독을 싣지 않음(이전 판 서버)') : null,
  };
}

/**
 * 취소 · 정정을 내놓는가 — 러너 판독 그대로(사람 주문 · 진행 중 · 취소 진행 아님). 아니면 그 까닭 한 줄.
 * `stateWord` = 주문 상태 코드의 사전 말.
 */
export function offerOf(o: WorkingOrder, stateWord: (code: string) => string): { ok: boolean; why: string | null } {
  if (o.human === null) return { ok: false, why: o.reading_why };
  if (!o.human) return { ok: false, why: '러너가 낸 주문 — 취소 · 정정은 러너가 관리(사람이 낸 주문만)' };
  if (o.cancelling) return { ok: false, why: '취소가 진행 중 — 증권사의 답을 기다림' };
  if (!o.working) return { ok: false, why: `진행 중인 주문이 아님${o.state ? `(${stateWord(o.state)})` : ''} — 취소 · 정정 대상 아님` };
  return { ok: true, why: null };
}

/** 남은 수량(전체 − 체결, 주) — 둘 중 하나라도 없으면 null. */
export function remainingOf(o: WorkingOrder): string | null {
  if (o.qty === null || o.filled === null) return null;
  const left = Number(o.qty) - Number(o.filled);
  return Number.isFinite(left) ? String(left) : null;
}

const same = (a: string, b: string): boolean => Number(a) === Number(b);

/**
 * 정정 칸 → 서버 칸(`ORDER_MODIFY {qty?, limit_price?}`) — 바뀐 것만 싣는다. 새 전체 수량은 이미 체결된 수량보다 많아야 하고,
 * 지정가는 지정가 주문만 고친다(러너 규칙). `cut` = 전체 수량을 줄이는 정정(취소 뒤 새 주문이라 대기 순서를 잃는다는 말을 앞에).
 */
export function modifyFieldsOf(
  o: WorkingOrder,
  qtyText: string,
  limitText: string,
  band: { upper: string; lower: string } | null = null,
): { ok: true; fields: OrderFields; cut: boolean } | { ok: false; why: string } {
  // 지정가만(T2.6): 정정 = 원주문 취소 뒤 같은 방식의 새 주문 — 장부의 옛 시장가 주문(T2.6 전)을 정정하면 시장가가 새로 나가므로
  // 어떤 칸도 정정하지 않는다(취소한 뒤 주문 창에서 지정가로). 장부가 시장가라고 적은 것은 그대로 보인다.
  if (o.order_kind !== 'LIMIT') return { ok: false, why: MARKET_MODIFY_WHY };
  const qty = qtyText.trim();
  const limit = limitText.trim();
  const fields: OrderFields = {};
  if (qty !== '' && !(o.qty !== null && /^\d+$/.test(qty) && same(qty, o.qty))) {
    // 익절 주문의 크기는 로트 전체(U9) — 러너가 수량 정정을 거부한다.
    if (o.take_profit) return { ok: false, why: '익절 주문의 크기는 로트 전체 — 가격만 옮기고, 수량은 줄이기로 바꾼다' };
    if (!/^\d+$/.test(qty) || Number(qty) <= 0) return { ok: false, why: '새 전체 수량 — 0보다 큰 정수(주)' };
    if (o.filled !== null && Number(qty) <= Number(o.filled)) {
      return { ok: false, why: `새 전체 수량은 이미 체결된 ${o.filled}주보다 많아야 한다` };
    }
    fields.qty = qty;
  }
  if (limit !== '' && !(o.limit_price !== null && /^\d+(\.\d+)?$/.test(limit) && same(limit, o.limit_price))) {
    if (!/^\d+(\.\d+)?$/.test(limit) || Number(limit) <= 0) return { ok: false, why: '새 지정가 — 0보다 큰 수' };
    // 오늘 가격 제한폭 밖이면 새 주문이 거부돼 원주문만 사라진다 — 보내기 전에.
    if (band && Number(limit) > Number(band.upper)) return { ok: false, why: `새 지정가가 오늘 상한가(${band.upper}) 위 — 새 주문이 거부돼 원주문만 사라진다` };
    if (band && Number(limit) < Number(band.lower)) return { ok: false, why: `새 지정가가 오늘 하한가(${band.lower}) 아래 — 새 주문이 거부돼 원주문만 사라진다` };
    fields.limit_price = limit;
  }
  if (fields.qty === undefined && fields.limit_price === undefined) {
    return { ok: false, why: '바꾼 것이 없음 — 수량이나 지정가를 고친다' };
  }
  const cut = fields.qty !== undefined && o.qty !== null && Number(fields.qty) < Number(o.qty);
  return { ok: true, fields, cut };
}

/** 옛 시장가 주문(T2.6 전, 장부 그대로)을 정정하려 할 때의 한 줄. */
export const MARKET_MODIFY_WHY = '시장가 주문(지정가만 받기 전에 낸 것)은 정정하지 않음 — 정정은 같은 방식의 새 주문이라 시장가가 다시 나간다: 취소한 뒤 주문 창에서 지정가로';

/**
 * 정정 명령의 칸 — 바뀐 칸(`modifyFieldsOf`)에 금액 재확인과 호가 거리 확인을 더한다. 호가 거리 확인(`confirm_deviation: true`)은 사람이
 * 체크했을 때만, 그리고 주문 창과 같은 스위치 하나(`SEND_CONFIRM_DEVIATION`)가 켜졌을 때만 싣는다.
 */
export function modifyPayload(
  fields: OrderFields,
  confirm: { highValue: boolean; deviation: boolean },
  sendConfirmDeviation: boolean = SEND_CONFIRM_DEVIATION,
): OrderFields {
  return {
    ...fields,
    ...(confirm.highValue ? { confirm_high_value: true as const } : {}),
    ...(sendConfirmDeviation && confirm.deviation ? { confirm_deviation: true as const } : {}),
  };
}
