import { describe, expect, it } from 'vitest';
import { SEND_CONFIRM_DEVIATION } from './orderTicket';
import { MARKET_MODIFY_WHY, modifyFieldsOf, modifyPayload, offerOf, remainingOf, workingOrderOf, type WorkingOrder } from './workingOrders';

// 서버 `runtime.rs` account_model `open_orders` 행 — 러너 판독(human · working · cancelling · position_id · filled)이 붙는다.
const row = {
  intent_id: 'I-1',
  account_id: 'KR-PAPER-1',
  instrument_id: '005930',
  side: 'BUY',
  order_kind: 'LIMIT',
  qty: '10',
  limit_price: '71200',
  state: 'ACK',
  human: true,
  working: true,
  cancelling: false,
  position_id: 'KR-PAPER-1:L-1',
  filled: '3',
};
const word = (code: string) => `말:${code}`;

function order(over: Record<string, unknown> = {}): WorkingOrder {
  const got = workingOrderOf({ ...row, ...over });
  if (!got) throw new Error('row not read');
  return got;
}

describe('workingOrderOf', () => {
  it('reads the runtime reading of a person order', () => {
    const o = order();
    expect(o).toMatchObject({ side: 'BUY', order_kind: 'LIMIT', human: true, working: true, cancelling: false, filled: '3', reading_why: null });
    expect(remainingOf(o)).toBe('7');
  });

  it('keeps the server reason when the reading failed, and names an older server', () => {
    const unread = order({ human: null, working: null, cancelling: null, position_id: null, filled: null, human_blank_reason: '집행 기록이 없음' });
    expect(unread.human).toBeNull();
    expect(unread.reading_why).toBe('집행 기록이 없음');
    const reading = ['human', 'working', 'cancelling', 'position_id', 'filled'];
    const old = Object.fromEntries(Object.entries(row).filter(([k]) => !reading.includes(k)));
    expect(workingOrderOf(old)?.reading_why).toContain('이전 판 서버');
  });

  it('is null without an order id or instrument', () => {
    expect(workingOrderOf({ ...row, intent_id: null })).toBeNull();
    expect(workingOrderOf({ ...row, instrument_id: 7 })).toBeNull();
  });
});

describe('offerOf', () => {
  it('offers a person working order only, by the runtime reading', () => {
    expect(offerOf(order(), word)).toEqual({ ok: true, why: null });
    expect(offerOf(order({ human: false }), word).why).toContain('러너가 낸 주문');
    expect(offerOf(order({ cancelling: true, working: false }), word).why).toContain('취소가 진행 중');
    expect(offerOf(order({ working: false, state: 'UNKNOWN' }), word).why).toContain('말:UNKNOWN');
  });
});

describe('modifyFieldsOf', () => {
  it('sends only what changed', () => {
    expect(modifyFieldsOf(order(), '10', '70900')).toEqual({ ok: true, fields: { limit_price: '70900' }, cut: false });
    expect(modifyFieldsOf(order(), '6', '71200')).toEqual({ ok: true, fields: { qty: '6' }, cut: true });
    expect(modifyFieldsOf(order(), '12', '71300.0')).toEqual({ ok: true, fields: { qty: '12', limit_price: '71300.0' }, cut: false });
  });

  it('refuses no change, a total at or below the filled, a price on a market order', () => {
    expect(modifyFieldsOf(order(), '10', '71200')).toMatchObject({ ok: false });
    expect(modifyFieldsOf(order(), '', '')).toMatchObject({ ok: false });
    expect(modifyFieldsOf(order(), '3', '')).toEqual({ ok: false, why: '새 전체 수량은 이미 체결된 3주보다 많아야 한다' });
    expect(modifyFieldsOf(order(), '2.5', '')).toMatchObject({ ok: false });
    expect(modifyFieldsOf(order({ order_kind: 'MARKET', limit_price: null }), '', '70000')).toEqual({ ok: false, why: MARKET_MODIFY_WHY });
    expect(modifyFieldsOf(order(), '', '-1')).toMatchObject({ ok: false });
  });

  it('no path creates a market order: an old ledger MARKET order is not modified at all (qty included) — cancel only', () => {
    const old = order({ order_kind: 'MARKET', limit_price: null });
    expect(old.order_kind).toBe('MARKET');
    expect(modifyFieldsOf(old, '12', '')).toEqual({ ok: false, why: MARKET_MODIFY_WHY });
    expect(modifyFieldsOf(order({ order_kind: null }), '12', '')).toEqual({ ok: false, why: MARKET_MODIFY_WHY });
    const fields = modifyFieldsOf(order(), '12', '71300');
    expect(fields.ok && 'order_type' in fields.fields).toBe(false);
  });

  it("moves a take-profit's price alone (U9)", () => {
    const tp = order({ take_profit: true, side: 'SELL', qty: '10', filled: '0', limit_price: '80000' });
    expect(tp.take_profit).toBe(true);
    expect(modifyFieldsOf(tp, '10', '82000')).toEqual({ ok: true, fields: { limit_price: '82000' }, cut: false });
    expect(modifyFieldsOf(tp, '6', '82000')).toMatchObject({ ok: false });
  });

  it('refuses a new limit outside the day band before the original is cancelled', () => {
    const band = { upper: '91000', lower: '49000' };
    expect(modifyFieldsOf(order(), '', '91100', band)).toMatchObject({ ok: false });
    expect(modifyFieldsOf(order(), '', '48000', band)).toMatchObject({ ok: false });
    expect(modifyFieldsOf(order(), '', '72000', band)).toMatchObject({ ok: true });
  });
});

describe('modifyPayload (confirm_deviation — the same one switch as the ticket)', () => {
  const fields = { limit_price: '72000' };
  it('with the switch on: a ticked confirm adds the field, an unticked one omits it', () => {
    expect(modifyPayload(fields, { highValue: false, deviation: true }, true)).toEqual({ limit_price: '72000', confirm_deviation: true });
    expect(modifyPayload(fields, { highValue: false, deviation: false }, true)).toEqual({ limit_price: '72000' });
    expect(modifyPayload(fields, { highValue: true, deviation: true }, true)).toEqual({ limit_price: '72000', confirm_high_value: true, confirm_deviation: true });
  });
  it('with the switch off nothing is added; the default is the shared constant', () => {
    expect(modifyPayload(fields, { highValue: false, deviation: true }, false)).toEqual({ limit_price: '72000' });
    expect('confirm_deviation' in modifyPayload(fields, { highValue: false, deviation: true })).toBe(SEND_CONFIRM_DEVIATION);
  });
});
