/**
 * 줄 기반 주문 창의 순수 모형(정민님 10-19) — 줄 조작 · 블록 머리 경고 · 서버 줄과의 차이 · 묶음 사유. 돈 계산은 없다(서버 몫).
 */
import { describe, expect, it } from 'vitest';
import {
  MAX_LEGS,
  addLine,
  applyRatio,
  atFloor,
  batchReason,
  entryStopWarn,
  invalWarn,
  pctQty,
  qtyOf,
  raiseOnly,
  removeLine,
  scaleTotal,
  sellChanges,
  spread,
  stopWarn,
  totalQty,
  tpWarn,
  type Line,
} from './lineOrder';

const L = (price: string, qty: string): Line => ({ price, qty });

describe('줄 조작', () => {
  it('수량 글자 · 합계 · 나누기(내림, 남는 주는 첫 줄)', () => {
    expect(qtyOf('1,200')).toBe(1200);
    expect(qtyOf('1.5')).toBeNull();
    expect(qtyOf('')).toBeNull();
    expect(totalQty([L('1', '10'), L('2', 'x'), L('3', '5')])).toBe(15);
    expect(spread([1, 2, 2], 30)).toEqual([6, 12, 12]);
    expect(spread([1, 1, 1], 31)).toEqual([11, 10, 10]);
  });

  it('추천 비율은 지금 합계를 그 비율로 — 모자란 줄은 더하고 남는 줄은 뺀다', () => {
    const legs = [L('265500', '30')];
    const r = applyRatio(legs, '1:2:2', (i) => (i === 1 ? '262000' : '259500'));
    expect(r).toEqual([L('265500', '6'), L('262000', '12'), L('259500', '12')]);
    // 새 줄 가격을 모르면 앞 줄 가격.
    expect(applyRatio([L('100', '3')], '1:1:1').map((l) => l.price)).toEqual(['100', '100', '100']);
    // 합계가 줄 수보다 적으면 줄마다 1주.
    expect(applyRatio([L('100', '0')], '1:1:1').map((l) => l.qty)).toEqual(['1', '1', '1']);
  });

  it('합계 칩은 줄 사이 비율을 그대로 두고 합계만 바꾼다', () => {
    expect(scaleTotal([L('1', '6'), L('2', '12'), L('3', '12')], 60).map((l) => l.qty)).toEqual(['12', '24', '24']);
    expect(scaleTotal([L('1', '0'), L('2', '0')], 9).map((l) => l.qty)).toEqual(['5', '4']);
  });

  it('더하기는 상한까지, 지우기는 최소 줄을 남긴다', () => {
    let legs = [L('1', '1')];
    for (let i = 0; i < 9; i += 1) legs = addLine(legs, MAX_LEGS, (last) => ({ ...(last as Line) }));
    expect(legs).toHaveLength(MAX_LEGS);
    expect(removeLine([L('1', '1')], 0, 1)).toHaveLength(1);
    expect(removeLine([L('1', '1'), L('2', '2')], 0, 1)).toEqual([L('2', '2')]);
  });

  it('보유 손절은 올리기만 — 바닥 아래 가격은 바닥으로, 바닥에서 ▼ 꺼짐', () => {
    const s = { price: '69100', qty: '30', floor: '69100' };
    expect(raiseOnly(s, '68000').price).toBe('69100');
    expect(raiseOnly(s, '70000').price).toBe('70000');
    expect(atFloor(s)).toBe(true);
    expect(atFloor({ ...s, price: '69200' })).toBe(false);
    expect(atFloor({ ...s, floor: null })).toBe(false);
  });
});

describe('블록 머리 경고(짧은 말만)', () => {
  const legs = [L('265500', '6'), L('262000', '12'), L('259500', '12')];
  it('진입 손절: 차수 이상이면 차수보다 낮게, 아니면 수량 차이, 같으면 없음', () => {
    expect(entryStopWarn(legs, [L('260000', '30')])).toBe('차수보다 낮게');
    expect(entryStopWarn(legs, [L('255500', '20')])).toBe('손절 없는 10주');
    expect(entryStopWarn(legs, [L('255500', '35')])).toBe('매수보다 5주 많음');
    expect(entryStopWarn(legs, [L('255500', '30')])).toBeNull();
    expect(entryStopWarn(legs, [])).toBe('손절 없음');
  });

  it('무효 · 익절 · 보유 손절', () => {
    expect(invalWarn('260000', legs)).toBe('차수보다 낮게');
    expect(invalWarn('257000', legs)).toBeNull();
    expect(invalWarn(null, legs)).toBeNull();
    expect(tpWarn([L('276500', '20')], 30, '매수')).toBe('익절선 없는 10주');
    expect(tpWarn([L('73400', '70')], 60, '보유')).toBe('보유보다 10주 많음');
    expect(tpWarn([], 30, '매수')).toBeNull();
    expect(stopWarn([L('69100', '30'), L('70600', '30')], 60)).toBeNull();
    expect(stopWarn([L('69100', '30')], 60)).toBe('손절선 없는 30주');
    // 대기 차수가 있으면 기준 = 줄 수량(보유 + 차수).
    expect(stopWarn([L('69100', '60'), L('70600', '30')], 80, '보유+차수')).toBe('보유+차수보다 10주 많음');
  });
});

describe('보낼 것 · 묶음 사유', () => {
  const base = { tps: [L('73400', '60')], stops: [L('69100', '30'), L('70600', '30')], inval: null };
  it('달라진 블록만 한 건씩 — 지금 팔기는 수량이 있을 때만', () => {
    const same = { sellNow: L('72500', '0'), tps: base.tps, stops: base.stops.map((s) => ({ ...s, floor: s.price })), inval: null };
    expect(sellChanges(same, base)).toEqual([]);
    const moved = { ...same, sellNow: L('72500', '15'), stops: [{ price: '69100', qty: '30', floor: '69100' }, { price: '71000', qty: '30', floor: '70600' }], inval: '67900' };
    expect(sellChanges(moved, base).map((c) => c.group)).toEqual(['sellNow', 'stops', 'inval']);
    // 쉼표만 다른 같은 값은 바뀐 것이 아님.
    expect(sellChanges({ ...same, tps: [L('73,400', '60')] }, base)).toEqual([]);
  });

  it('사유 = 고정 문장(리드 10-19)', () => {
    expect(batchReason({ legs: 3, stops: 2, tps: 1, inval: true })).toBe('데스크 주문 창: 매수 3차 · 손절 2 · 익절 1 · 무효');
    expect(batchReason({ legs: 1, buyAdd: true })).toBe('데스크 주문 창: 추가 매수');
    expect(batchReason({ sellNow: true, tps: 1 })).toBe('데스크 주문 창: 지금 팔기 · 익절 1');
    expect(pctQty(60, 25)).toBe(15);
  });
});
