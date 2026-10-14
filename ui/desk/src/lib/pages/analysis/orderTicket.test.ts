import { describe, expect, it } from 'vitest';
import {
  addRuleWhy,
  bandWhy,
  entryRuleWhy,
  fieldsOf,
  linesOf,
  modifyNeedsAmountConfirm,
  needsAmountConfirm,
  priceString,
  restingSellNote,
  tifChoices,
  type Draft,
} from './orderTicket';

const buy: Draft = { market: 'KR', side: 'BUY', type: 'LIMIT', qty: '10', limit: '71200', stop: '68000', tp: '80000', tif: 'DAY', sellAll: false, playbook: 'none' };

describe('주문 창 칸 규칙(§9-6)', () => {
  it('신규 매수는 종목 · 손절선 · 지정가를 서버 칸으로 옮긴다', () => {
    const got = fieldsOf(buy, 'SHADOW', 'KR-005930', false);
    expect(got).toEqual({
      ok: true,
      kind: 'NEW_ENTRY',
      fields: { instrument_id: 'KR-005930', side: 'BUY', qty: '10', stop_line: '68000', tp_line: '80000', order_type: 'LIMIT', tif: 'DAY', limit_price: '71200' },
    });
  });
  it('관리 방식(§9-3): 없음은 칸을 보내지 않고, 고른 플레이북은 러너 철자로 신규 매수에만 싣는다', () => {
    const plain = fieldsOf(buy, 'SHADOW', 'KR-005930', false);
    expect(plain.ok && 'playbook' in plain.fields).toBe(false);
    const pulled = fieldsOf({ ...buy, playbook: 'PB_PULL' }, 'SHADOW', 'KR-005930', false);
    expect(pulled.ok && pulled.fields.playbook).toBe('PB_PULL');
    const sold = fieldsOf({ ...buy, side: 'SELL', qty: '3', playbook: 'PB_BRK' }, 'SHADOW', null, false);
    expect(sold.ok && 'playbook' in sold.fields).toBe(false);
  });
  it('익절선은 진입 지정가보다 위(U9 TP_NOT_ABOVE_ENTRY) — 시장가는 러너 몫', () => {
    expect(fieldsOf({ ...buy, tp: '71200' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf({ ...buy, tp: '71300' }, 'SHADOW', 'KR-005930', false).ok).toBe(true);
    expect(fieldsOf({ ...buy, type: 'MARKET', tp: '71200' }, 'SHADOW', 'KR-005930', false).ok).toBe(true);
  });
  it('손절선 없는 매수 · 러너 종목 표에 없는 종목 · 소수 수량은 보내기 전에 막는다', () => {
    expect(fieldsOf({ ...buy, stop: '' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf(buy, 'SHADOW', null, false).ok).toBe(false);
    expect(fieldsOf({ ...buy, qty: '1.5' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
  });
  it('시장가는 가격을 싣지 않고, 매도는 줄이기 · 청산', () => {
    const market = fieldsOf({ ...buy, type: 'MARKET' }, 'SHADOW', 'KR-005930', false);
    expect(market.ok && 'limit_price' in market.fields).toBe(false);
    const reduce = fieldsOf({ ...buy, side: 'SELL', qty: '3' }, 'KIS_PAPER', null, false);
    expect(reduce.ok && reduce.kind).toBe('REDUCE');
    const exit = fieldsOf({ ...buy, side: 'SELL', sellAll: true }, 'KIS_PAPER', null, false);
    expect(exit.ok && exit.kind).toBe('EXIT');
    expect(exit.ok && 'qty' in exit.fields).toBe(false);
  });
  it('체결 조건은 거래처가 받는 것만 — 시가는 토스 국장, 종가는 토스 미장 지정가', () => {
    expect(tifChoices('SHADOW', 'KR', 'LIMIT')).toEqual(['DAY']);
    expect(tifChoices('TOSS', 'KR', 'LIMIT')).toEqual(['DAY', 'OPG']);
    expect(tifChoices('TOSS', 'US', 'LIMIT')).toEqual(['DAY', 'CLS']);
    expect(tifChoices('TOSS', 'US', 'MARKET')).toEqual(['DAY']);
    expect(fieldsOf({ ...buy, tif: 'OPG' }, 'KIS_PAPER', 'KR-005930', false).ok).toBe(false);
  });
  it('끈 가격은 시장 자릿수로 — 호가 단위는 서버 몫', () => {
    expect(priceString('KR', 71234.6)).toBe('71235');
    expect(priceString('US', 412.567)).toBe('412.57');
    expect(priceString('US', 0.12346)).toBe('0.1235');
  });
  it('선 — 지정가 · 손절 · 익절(매수만)', () => {
    expect(linesOf(buy).map((l) => l.key)).toEqual(['limit', 'stop', 'tp']);
    expect(linesOf({ ...buy, side: 'SELL' }).map((l) => l.key)).toEqual(['limit']);
    expect(linesOf({ ...buy, stop: 'abc' }).map((l) => l.key)).toEqual(['limit', 'tp']);
  });
  it('실거래만 금액 재확인 — 국장 지정가는 1억 원 이상일 때, 시장가 · 미장은 늘', () => {
    expect(needsAmountConfirm('SHADOW', { ...buy, qty: '10000' })).toBe(false);
    expect(needsAmountConfirm('LIVE', buy)).toBe(false);
    expect(needsAmountConfirm('LIVE', { ...buy, qty: '1405' })).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, type: 'MARKET' })).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, market: 'US' })).toBe(true);
  });
});

describe('추가 매수(ADD, §9-3)', () => {
  const add: Draft = { ...buy, add: true, limit: '72000', qty: '5' };
  it('고른 로트에 수량 · 방식 · 조건만 싣는다(손절 · 익절 · 관리 방식은 로트의 것)', () => {
    expect(fieldsOf(add, 'SHADOW', null, false)).toEqual({ ok: true, kind: 'ADD', fields: { qty: '5', order_type: 'LIMIT', tif: 'DAY', limit_price: '72000' } });
    expect(fieldsOf({ ...add, qty: '0' }, 'SHADOW', null, false).ok).toBe(false);
    expect(linesOf(add).map((l) => l.key)).toEqual(['limit']);
  });
  it('평단 아래도 되고, 무효화선(지금 손절) 이하만 그 까닭 한 줄(정민님 교정 10-15)', () => {
    const lot = { stop: '68000' };
    expect(addRuleWhy(add, lot)).toBeNull();
    // 평단(예: 70,000) 아래라도 무효화선 위면 된다.
    expect(addRuleWhy({ ...add, limit: '69000' }, lot)).toBeNull();
    expect(addRuleWhy({ ...add, limit: '68000' }, lot)).toContain('무효화선 68000');
    expect(addRuleWhy({ ...add, type: 'MARKET' }, lot)).toBeNull();
    expect(addRuleWhy({ ...add, limit: '60000' }, { stop: null })).toBeNull();
    expect(addRuleWhy(buy, lot)).toBeNull();
  });
});

describe('가격 제한폭 · 정정 금액 재확인(리드 10-15)', () => {
  const band = { upper: '91000', lower: '49000' };
  it('지정가가 오늘 제한폭 밖이면 보내기 전에 그 까닭', () => {
    expect(bandWhy('LIMIT', '91100', band)).toContain('상한가(91000) 위');
    expect(bandWhy('LIMIT', '48900', band)).toContain('하한가(49000) 아래');
    expect(bandWhy('LIMIT', '70000', band)).toBeNull();
    expect(bandWhy('MARKET', '99999', band)).toBeNull();
    expect(bandWhy('LIMIT', '99999', null)).toBeNull();
  });
  it('정정은 새 금액으로 다시 확인 — 실거래 1억 원 이상 · 미장 · 값 없음', () => {
    const order = { qty: '1000', limit_price: '70000' };
    expect(modifyNeedsAmountConfirm('PAPER', 'KR', order, { qty: '5000' })).toBe(false);
    expect(modifyNeedsAmountConfirm('LIVE', 'KR', order, { limit_price: '69000' })).toBe(false);
    expect(modifyNeedsAmountConfirm('LIVE', 'KR', order, { qty: '1500' })).toBe(true);
    expect(modifyNeedsAmountConfirm('LIVE', 'US', order, { qty: '2' })).toBe(true);
    expect(modifyNeedsAmountConfirm('LIVE', 'KR', { qty: '10', limit_price: null }, { qty: '12' })).toBe(true);
  });
});

describe('걸린 지정가 매도와 백업 손절(안전 감사 5)', () => {
  it('실거래 계좌의 지정가 매도에만', () => {
    expect(restingSellNote('LIVE', { side: 'SELL', type: 'LIMIT' })).toBe(true);
    expect(restingSellNote('LIVE', { side: 'SELL', type: 'MARKET' })).toBe(false);
    expect(restingSellNote('LIVE', { side: 'BUY', type: 'LIMIT' })).toBe(false);
    expect(restingSellNote('PAPER', { side: 'SELL', type: 'LIMIT' })).toBe(false);
    expect(restingSellNote(null, { side: 'SELL', type: 'LIMIT' })).toBe(false);
  });
});

describe('같은 종목 두 번째 진입의 무효화선(리드 10-15)', () => {
  it('보유 로트의 지금 손절(여럿이면 가장 높은 것) 이하면 그 까닭, 보유 없거나 시장가면 러너 몫', () => {
    const lots = [{ stop: '68000' }, { stop: '69500' }, { stop: null }];
    expect(entryRuleWhy({ ...buy, limit: '69500' }, lots)).toContain('무효화선 69500');
    expect(entryRuleWhy({ ...buy, limit: '69600' }, lots)).toBeNull();
    expect(entryRuleWhy({ ...buy, limit: '60000' }, [])).toBeNull();
    expect(entryRuleWhy({ ...buy, type: 'MARKET', limit: '60000' }, lots)).toBeNull();
    expect(entryRuleWhy({ ...buy, add: true, limit: '60000' }, lots)).toBeNull();
    expect(entryRuleWhy({ ...buy, side: 'SELL', limit: '60000' }, lots)).toBeNull();
  });
});
