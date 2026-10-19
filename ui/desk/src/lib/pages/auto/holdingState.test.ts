/**
 * 자동매매 보유 표의 '가까운 손절까지' · '지금 상태'(정민님 10-19 변경 2) — 서버 값을 고르고 서버 코드를 말로만 옮긴다.
 */
import { describe, expect, it } from 'vitest';
import type { SellSlot, SlotStop } from '../../data/sellSlot';
import { holdingState, nearestStop, slotOf } from './holdingState';

const stop = (o: Partial<SlotStop>): SlotStop => ({
  kind: 'STRUCTURE',
  position_id: 'P1',
  price: '69100',
  qty: '30',
  near_stop: '69800',
  near_stop_blank_reason: null,
  distance_bp: 468,
  distance_bp_blank_reason: null,
  near: false,
  near_blank_reason: null,
  n: null,
  state: null,
  floor: null,
  pnl_at_line: null,
  pnl_at_line_nav_bp: null,
  pnl_at_line_r_bp: null,
  ...o,
});

const slot = (o: Partial<SellSlot>): SellSlot => ({
  account_id: 'A',
  instrument_id: 'KR:005930',
  symbol: '005930',
  symbol_blank_reason: null,
  state: 'NONE',
  state_blank_reason: null,
  order: null,
  order_blank_reason: null,
  orders_open: 0,
  orders_open_blank_reason: null,
  take_profits: [],
  take_profits_blank_reason: null,
  stops: [stop({})],
  lots: [],
  bid: { price: '72500', observed_at: null, estimate: true },
  bid_blank_reason: null,
  person_sell: null,
  person_sell_blank_reason: null,
  ...o,
});

const lot = { position_id: 'P1', account_id: 'A', instrument_id: 'KR:005930' };

describe('가까운 손절까지 · 지금 상태', () => {
  it('그 로트의 손절선 중 서버 거리가 가장 작은 것 — 거리가 없으면 그 사유', () => {
    const s = slot({ stops: [stop({}), stop({ kind: 'TP1_HALF', price: '71200', qty: '15', distance_bp: 179 }), stop({ position_id: 'P2', distance_bp: 3 })] });
    expect(slotOf([s], lot)).toBe(s);
    const n = nearestStop(s, 'P1', null);
    expect(n.stop?.kind).toBe('TP1_HALF');
    expect(n.why).toBeNull();
    const noBid = nearestStop(slot({ stops: [stop({ distance_bp: null, distance_bp_blank_reason: '수집기 실시간 호가를 읽지 못함' })] }), 'P1', null);
    expect(noBid.stop?.kind).toBe('STRUCTURE');
    expect(noBid.why).toContain('호가');
    expect(nearestStop(null, 'P1', '매도 자리 조회 실패').why).toBe('매도 자리 조회 실패');
  });

  it('우선순위: 매도가 움직이는 중 → 걸린 매도 → 손절선 가까움 → 저항대 판단 → 보유, 둘까지', () => {
    const near = stop({ near: true, distance_bp: 40 });
    const mgmt = { management: { profile: null, profile_blank_reason: null, band: { watch: { lo: '72400', hi: '72900', strength_milli: 800, id: null, tf: 'H1', touched_end: null, unclear: false, judged: 1 }, last: null, passed: [], passed_ids: [], breakout_floor: null, reject_due: false, half_due: false, half_taken: false }, band_blank_reason: null, day_surge: null, day_surge_blank_reason: null, day_climax: null, day_climax_blank_reason: null, rebuy: null, rebuy_blank_reason: null } };
    const s = slot({ state: 'TP_LIMIT', stops: [near] });
    const st = holdingState(mgmt, s, nearestStop(s, 'P1', null), null);
    expect(st.codes).toEqual(['TP_RESTING', 'NEAR_STOP']);
    expect(st.text).toBe('익절 지정가 걸림 · 손절선 근처');
    const quiet = slot({});
    expect(holdingState({ management: null }, quiet, nearestStop(quiet, 'P1', null), null).text).toBe('보유 · 손절 대기');
    expect(holdingState(mgmt, quiet, nearestStop(quiet, 'P1', null), null).text).toBe('저항 띠 판단 중');
    const unread = slot({ state: null, state_blank_reason: '러너 주문을 읽지 못함' });
    const u = holdingState({ management: null }, unread, nearestStop(unread, 'P1', null), null);
    expect(u.codes).toEqual(['SLOT_UNREAD']);
    expect(u.tip).toContain('러너 주문을 읽지 못함');
  });
});
