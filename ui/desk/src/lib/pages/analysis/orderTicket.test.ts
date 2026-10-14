import { describe, expect, it } from 'vitest';
import { fieldsOf, linesOf, needsAmountConfirm, priceString, tifChoices, type Draft } from './orderTicket';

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
