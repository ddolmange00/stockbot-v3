import { describe, expect, it } from 'vitest';
import { parseSellSlots, ppmText, sellSlotPath, slotCauseText, tpReasonDetail } from './sellSlot';

// 서버 `analysis/sell_slot.rs` `read()` 의 모양 — 값이 null 인 칸에만 `<칸>_blank_reason` 이 붙는다.
const band = {
  basis: 'ENTRY_ATR',
  atr: '30',
  tp_arm_atr_ppm: 250000,
  near_stop_disarm_atr_ppm: 500000,
  rest_from: '1693',
  near_stop: '1415',
  stop_line: '1400',
};

const slot = {
  account_id: 'KR-PAPER-1',
  instrument_id: 'KR:005930',
  symbol: '005930',
  state: 'TP_LIMIT',
  order: {
    intent_id: 'pm:LOT:HUMAN_TP:1',
    position_id: 'KR-PAPER-1:LOT',
    kind: 'TAKE_PROFIT',
    who: 'SYSTEM',
    side: 'SELL',
    order_type: 'LIMIT',
    price: '1700',
    qty: '100',
    filled: '0',
    venue_state: 'WORKING',
    covers: 'TP_LINE',
  },
  orders_open: 1,
  take_profits: [
    {
      kind: 'HUMAN_TP',
      position_id: 'KR-PAPER-1:LOT',
      line: '1700',
      qty_on_touch: '100',
      band,
      status: 'RESTING',
      reason: { code: 'DESK_TP_RESTS', args: { basis: 'ENTRY_ATR', rest_from: '1693' } },
    },
  ],
  stops: [
    { kind: 'STRUCTURE', position_id: 'KR-PAPER-1:LOT', price: '1400', qty: '50', near_stop: '1415' },
    { kind: 'TP1_HALF', position_id: 'KR-PAPER-1:LOT', price: '1550', qty: '50', near_stop: '1565' },
  ],
  bid: { price: '1695', observed_at: '2026-10-18T01:00:00.000000Z', estimate: true },
};

const data = {
  market: 'KR',
  symbol: '005930',
  runtime_source: { kind: 'RUNTIME', status: 'READY', blank_reason: null },
  rule: '매도 주문은 계좌 · 종목마다 한 번에 하나 — …',
  slots: [slot],
  row_defects: [],
};

const envelope = (d: unknown, schema = 'ui.sell_slot.v1') => ({
  schema,
  snapshot_id: '0123456789abcdef',
  generated_at: '2026-10-18T01:00:01Z',
  source: { kind: 'RUNTIME', files: [] },
  data: d,
});

describe('매도 자리(ui.sell_slot.v1)', () => {
  it('걸린 익절 주문 · 지켜보는 익절선 · 수량별 손절선 · 매수 1호가(추정)를 서버 값 그대로', () => {
    const got = parseSellSlots(envelope(data)).data;
    expect(got.rule).toContain('한 번에 하나');
    // 4e02a8961 전 서버 = sell_all 칸 없음(null), 뒤 = 서버 문장 그대로.
    expect(got.sell_all).toBeNull();
    expect(parseSellSlots(envelope({ ...data, sell_all: '사람의 전량 매도 — 청산은 …' })).data.sell_all).toContain('청산');
    const s = got.slots[0];
    expect(s.state).toBe('TP_LIMIT');
    expect(s.order).toMatchObject({ kind: 'TAKE_PROFIT', who: 'SYSTEM', order_type: 'LIMIT', price: '1700', venue_state: 'WORKING', covers: 'TP_LINE' });
    expect(s.take_profits[0]).toMatchObject({ kind: 'HUMAN_TP', line: '1700', status: 'RESTING', reason: { code: 'DESK_TP_RESTS' } });
    expect(s.take_profits[0].band).toMatchObject({ basis: 'ENTRY_ATR', atr: '30', rest_from: '1693', near_stop: '1415' });
    expect(s.stops.map((x) => [x.kind, x.price, x.qty, x.near_stop])).toEqual([
      ['STRUCTURE', '1400', '50', '1415'],
      ['TP1_HALF', '1550', '50', '1565'],
    ]);
    expect(s.bid).toEqual({ price: '1695', observed_at: '2026-10-18T01:00:00.000000Z', estimate: true });
  });

  it('빈 자리 · 닿을 때만 구간 · 읽지 못한 호가는 null 과 그 사유(0 으로 바꾸지 않음)', () => {
    const empty = {
      ...slot,
      state: 'NONE',
      order: null,
      order_blank_reason: { code: 'NOT_APPLICABLE', text: '걸린 매도 없음 — 매도 자리가 비어 있음' },
      orders_open: 0,
      take_profits: [
        {
          ...slot.take_profits[0],
          band: {
            ...band,
            basis: 'TOUCH_FALLBACK',
            atr: null,
            atr_blank_reason: { code: 'NOT_APPLICABLE', text: '진입 때 일봉 ATR 없음 — 익절선에 닿을 때만 걸고' },
            rest_from: '1700',
            near_stop: null,
            near_stop_blank_reason: { code: 'NOT_APPLICABLE', text: '진입 때 일봉 ATR 없음' },
          },
          status: 'WATCHING',
          reason: { code: 'DESK_TP_BID_UNKNOWN', args: { detail: '매수 1호가 없음' } },
        },
      ],
      stops: [{ kind: 'STRUCTURE', position_id: 'KR-PAPER-1:LOT', price: '950', qty: '30', near_stop: null, near_stop_blank_reason: { code: 'NOT_APPLICABLE', text: '진입 때 일봉 ATR 없음 — 손절선 가까움 구간 없음' } }],
      bid: null,
      bid_blank_reason: { code: 'UNJUDGEABLE', cause: 'QUOTE_ABSENT', text: '매수 1호가 없음 — 수집기 실시간 호가에 이 종목이 없음' },
    };
    const s = parseSellSlots(envelope({ ...data, slots: [empty] })).data.slots[0];
    expect(s.order).toBeNull();
    expect(s.order_blank_reason).toContain('매도 자리가 비어');
    expect(s.take_profits[0].band.atr).toBeNull();
    expect(s.take_profits[0].band.near_stop_blank_reason).toContain('ATR 없음');
    expect(s.stops[0].near_stop).toBeNull();
    expect(s.stops[0].near_stop_blank_reason).toContain('손절선 가까움');
    expect(s.bid).toBeNull();
    expect(s.bid_blank_reason).toContain('수집기');
    const why = s.take_profits[0].reason;
    if (!why) throw new Error('reason');
    expect(tpReasonDetail(why)).toBe('매수 1호가 없음');
  });

  it('서버가 보내지 않는 상태(설계 그림의 PROTECT_LIMIT) · 확정 매수 1호가는 계약 위반', () => {
    expect(() => parseSellSlots(envelope({ ...data, slots: [{ ...slot, state: 'PROTECT_LIMIT' }] }))).toThrow();
    expect(() => parseSellSlots(envelope({ ...data, slots: [{ ...slot, bid: { ...slot.bid, estimate: false } }] }))).toThrow();
    expect(() => parseSellSlots(envelope({ ...data, slots: [{ ...slot, take_profits: [{ ...slot.take_profits[0], reason: { code: 'DESK_TP_GUESS', args: {} } }] }] }))).toThrow();
    expect(() => parseSellSlots(envelope(data, 'ui.sell_slot.v0'))).toThrow();
  });

  it('시스템 보호 청산(시장가)의 가격 칸은 null 과 그 사유', () => {
    const exiting = {
      ...slot,
      state: 'EXITING',
      order: { ...slot.order, kind: 'SYSTEM_EXIT', order_type: 'MARKET', price: null, price_blank_reason: { code: 'NOT_APPLICABLE', text: '시장가 매도 — 시스템의 보호 청산(손절)' }, covers: 'EXIT' },
    };
    const o = parseSellSlots(envelope({ ...data, slots: [exiting] })).data.slots[0].order;
    expect(o).toMatchObject({ kind: 'SYSTEM_EXIT', order_type: 'MARKET', price: null });
    expect(o?.price_blank_reason).toContain('보호 청산');
  });

  it('사람 매도가 이 자리에서 하는 일(ccac2dc9f) — 서버 문장 그대로, 다섯 효과만, 옛 서버는 null', () => {
    const cancels = { effect: 'CANCELS_FIRST', code: 'EXIT_WORKING', text: '걸린 익절 주문(또는 두 번째 익절)을 먼저 취소하고, 취소가 확인되면 사람의 지정가로 걸림' };
    const got = parseSellSlots(envelope({ ...data, slots: [{ ...slot, person_sell: cancels }] })).data.slots[0].person_sell;
    expect(got).toEqual({ ...cancels, code_blank_reason: null });
    const rests = { effect: 'RESTS', code: null, code_blank_reason: { code: 'NOT_APPLICABLE', text: '보류 없이 바로 판단됨 — 거치는 보류 코드 없음' }, text: '매도 자리가 비어 있음 — 사람의 지정가 매도는 바로 그 가격에 걸리고' };
    const r = parseSellSlots(envelope({ ...data, slots: [{ ...slot, state: 'NONE', person_sell: rests }] })).data.slots[0].person_sell;
    expect(r?.code).toBeNull();
    expect(r?.code_blank_reason).toContain('보류 없이');
    expect(parseSellSlots(envelope(data)).data.slots[0].person_sell).toBeNull();
    expect(() => parseSellSlots(envelope({ ...data, slots: [{ ...slot, person_sell: { ...cancels, effect: 'PROTECTS' } }] }))).toThrow();
  });

  it('사유 인자 한 줄 · ppm 배수 · 주소', () => {
    expect(tpReasonDetail({ code: 'DESK_TP_NEAR_STOP', args: { basis: 'ENTRY_ATR', bid: '1410', near_stop: '1415', rest_from: '1693' } })).toBe('매수 1호가 1410 · 손절선 가까움 1415 이하');
    expect(tpReasonDetail({ code: 'DESK_TP_UNDER_BAND', args: { basis: 'ENTRY_ATR', bid: '1692', line: '1700', rest_from: '1693' } })).toBe('매수 1호가 1692 · 거는 구간 1693 이상 · 익절선 1700');
    expect(tpReasonDetail({ code: 'DESK_TP_SLOT_TAKEN', args: { intent_id: 'pm:LOT:HUMAN_REDUCE:1' } })).toBe('자리를 차지한 주문 pm:LOT:HUMAN_REDUCE:1');
    expect(ppmText(250000)).toBe('0.25');
    expect(ppmText(500000)).toBe('0.5');
    expect(sellSlotPath('KR', '005930')).toBe('/api/v1/runtime/sell-slots?market=KR&symbol=005930');
    expect(sellSlotPath('US')).toBe('/api/v1/runtime/sell-slots?market=US');
  });
  it('시스템 익절의 출처(강한 저항대 판단)와 걸린 매도의 원인 — 서버 문장 그대로, 그 전 서버는 null', () => {
    expect(parseSellSlots(envelope(data)).data.auto_take_profit).toBeNull();
    expect(parseSellSlots(envelope(data)).data.slots[0].order?.cause).toBeNull();
    const auto = {
      source: 'STRONG_BAND_JUDGMENT',
      rows: [
        { row: 'x11', code: 'EXIT_BAND_REJECT_TAKE_PROFIT', sells: 'WHOLE_LOT', text: '강한 저항대에서 거절이 확인되면 로트 전체를 판다' },
        { row: 'x12', code: 'EXIT_BAND_UNCLEAR_HALF', sells: 'HALF', text: '스윙 로트가 처음 애매 판정을 받으면 절반' },
      ],
      order: '시스템의 시장가 매도',
      tp2: 'TP2 선은 그려지고 기록되지만 닿아도 팔지 않음',
      person_lot: '사람이 연 로트는 시스템이 익절하지 않음',
    };
    const exiting = { ...slot, state: 'EXITING', order: { ...slot.order, kind: 'SYSTEM_EXIT', order_type: 'MARKET', price: null, price_blank_reason: '시장가 매도', cause: 'EXIT_BAND_REJECT_TAKE_PROFIT', covers: 'EXIT' } };
    const got = parseSellSlots(envelope({ ...data, auto_take_profit: auto, slots: [exiting] })).data;
    expect(got.auto_take_profit?.rows.map((r) => r.sells)).toEqual(['WHOLE_LOT', 'HALF']);
    const o = got.slots[0].order;
    expect(o?.cause).toBe('EXIT_BAND_REJECT_TAKE_PROFIT');
    expect(slotCauseText(o?.cause ?? null, got.auto_take_profit, () => null)).toBe('강한 저항대 익절(로트 전부)');
    // 저항대 행이 아닌 원인은 사유 사전의 말, 사전에도 없으면 null(원 코드는 툴팁).
    expect(slotCauseText('EXIT_STOP', got.auto_take_profit, (c) => (c === 'EXIT_STOP' ? '손절' : null))).toBe('손절');
    expect(slotCauseText(null, got.auto_take_profit, () => '—')).toBeNull();
  });
  it('러너의 걸린 주문을 읽지 못하면 자리 상태 · 미종료 수 · 사람 매도 효과 · 익절선 상태 = null + 그 사유(빈 자리로 보이지 않음, G2-T3 M2)', () => {
    const why = '러너의 걸린 주문을 읽지 못함 — 매도 자리 상태 · 걸린 매도 · 익절선 상태를 말하지 못함';
    const unread = {
      ...slot,
      state: null,
      state_blank_reason: why,
      order: null,
      order_blank_reason: why,
      orders_open: null,
      orders_open_blank_reason: why,
      person_sell: null,
      person_sell_blank_reason: why,
      take_profits: [{ ...slot.take_profits[0], status: null, status_blank_reason: why, reason: null, reason_blank_reason: why }],
    };
    const s = parseSellSlots(envelope({ ...data, slots: [unread] })).data.slots[0];
    expect(s.state).toBeNull();
    expect(s.state_blank_reason).toBe(why);
    expect(s.orders_open).toBeNull();
    expect(s.person_sell).toBeNull();
    expect(s.person_sell_blank_reason).toBe(why);
    expect(s.take_profits[0].status).toBeNull();
    expect(s.take_profits[0].reason).toBeNull();
    expect(s.take_profits[0].status_blank_reason).toBe(why);
  });
});
