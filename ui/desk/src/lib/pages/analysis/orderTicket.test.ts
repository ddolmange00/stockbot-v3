import { describe, expect, it } from 'vitest';
import { parseReceiptData } from '../../data/commands';
import {
  addRuleWhy,
  amountOk,
  bandWhy,
  decimalStep,
  entryRuleWhy,
  fieldsOf,
  linesOf,
  modifyNeedsAmountConfirm,
  needsAmountConfirm,
  priceString,
  reduceWhy,
  rBpOf,
  R_TEXT_WHY,
  restingSellNote,
  SELL_ALL_HINT,
  SEND_CONFIRM_DEVIATION,
  sameDecimal,
  tickDownFix,
  tickStep,
  tifChoices,
  type Draft,
} from './orderTicket';

const buy: Draft = {
  market: 'KR',
  side: 'BUY',
  basis: 'SHARES',
  qty: '10',
  amount: '',
  pctBp: null,
  limit: '71200',
  stop: '68000',
  tp: '80000',
  tif: 'DAY',
  sellAll: false,
  playbook: 'none',
};

describe('주문 창 칸 규칙(§9-6 · 지정가만)', () => {
  it('신규 매수는 종목 · 손절선 · 지정가를 서버 칸으로 옮긴다 — 주문 방식은 늘 LIMIT', () => {
    const got = fieldsOf(buy, 'SHADOW', 'KR-005930', false);
    expect(got).toEqual({
      ok: true,
      kind: 'NEW_ENTRY',
      fields: { instrument_id: 'KR-005930', side: 'BUY', qty: '10', stop_line: '68000', tp_line: '80000', order_type: 'LIMIT', tif: 'DAY', limit_price: '71200' },
    });
  });
  it('시장가는 없다 — 지정가가 비면 보내기 전에 막고, 어떤 주문도 MARKET 을 싣지 않는다', () => {
    expect(fieldsOf({ ...buy, limit: '' }, 'SHADOW', 'KR-005930', false)).toEqual({ ok: false, why: '지정가 — 0보다 큰 수를 적는다(시장가 주문은 없음)' });
    for (const d of [buy, { ...buy, side: 'SELL' as const, qty: '3' }, { ...buy, side: 'SELL' as const, sellAll: true }, { ...buy, add: true }]) {
      const got = fieldsOf(d, 'KIS_PAPER', 'KR-005930', false);
      expect(got.ok && got.fields.order_type).toBe('LIMIT');
    }
  });
  it('관리 방식(§9-3): 없음은 칸을 보내지 않고, 고른 플레이북은 러너 철자로 신규 매수에만 싣는다', () => {
    const plain = fieldsOf(buy, 'SHADOW', 'KR-005930', false);
    expect(plain.ok && 'playbook' in plain.fields).toBe(false);
    const pulled = fieldsOf({ ...buy, playbook: 'PB_PULL' }, 'SHADOW', 'KR-005930', false);
    expect(pulled.ok && pulled.fields.playbook).toBe('PB_PULL');
    const sold = fieldsOf({ ...buy, side: 'SELL', qty: '3', playbook: 'PB_BRK' }, 'SHADOW', null, false);
    expect(sold.ok && 'playbook' in sold.fields).toBe(false);
  });
  it('익절선은 진입 지정가보다 위(U9 TP_NOT_ABOVE_ENTRY)', () => {
    expect(fieldsOf({ ...buy, tp: '71200' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf({ ...buy, tp: '71300' }, 'SHADOW', 'KR-005930', false).ok).toBe(true);
  });
  it('손절선 없는 매수 · 러너 종목 표에 없는 종목 · 소수 수량은 보내기 전에 막는다', () => {
    expect(fieldsOf({ ...buy, stop: '' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf(buy, 'SHADOW', null, false).ok).toBe(false);
    expect(fieldsOf({ ...buy, qty: '1.5' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
  });
  it('매도는 줄이기 · 청산 — 청산은 수량 칸을 싣지 않는다', () => {
    const reduce = fieldsOf({ ...buy, side: 'SELL', qty: '3' }, 'KIS_PAPER', null, false);
    expect(reduce.ok && reduce.kind).toBe('REDUCE');
    const exit = fieldsOf({ ...buy, side: 'SELL', sellAll: true, basis: 'CASH_PCT', pctBp: 5000 }, 'KIS_PAPER', null, false);
    expect(exit).toEqual({ ok: true, kind: 'EXIT', fields: { order_type: 'LIMIT', tif: 'DAY', limit_price: '71200' } });
  });
  it('체결 조건은 거래처가 받는 것만 — 시가는 토스 국장, 종가는 토스 미장(지정가라 늘)', () => {
    expect(tifChoices('SHADOW', 'KR')).toEqual(['DAY']);
    expect(tifChoices('KIS_PAPER', 'US')).toEqual(['DAY']);
    expect(tifChoices('TOSS', 'KR')).toEqual(['DAY', 'OPG']);
    expect(tifChoices('TOSS', 'US')).toEqual(['DAY', 'CLS']);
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
});

describe('수량 기준(T2.6 — 금액 · 가용 % 의 주 수는 서버가 정함)', () => {
  it('가용 % 는 qty_basis CASH_PCT 와 pct_bp(숫자)만 — qty 를 싣지 않는다', () => {
    const got = fieldsOf({ ...buy, basis: 'CASH_PCT', pctBp: 2500, qty: '99' }, 'SHADOW', 'KR-005930', false);
    expect(got.ok && got.fields).toMatchObject({ qty_basis: 'CASH_PCT', pct_bp: 2500 });
    expect(got.ok && 'qty' in got.fields).toBe(false);
    expect(fieldsOf({ ...buy, basis: 'CASH_PCT', pctBp: null }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf({ ...buy, basis: 'CASH_PCT', pctBp: 10001 }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf({ ...buy, basis: 'CASH_PCT', pctBp: 12.5 }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
  });
  it('금액은 qty_basis AMOUNT 와 amount — 국장 원 정수, 미장 소수 넷째까지(반올림하지 않고 막음)', () => {
    const got = fieldsOf({ ...buy, basis: 'AMOUNT', amount: '1000000' }, 'SHADOW', 'KR-005930', false);
    expect(got.ok && got.fields).toMatchObject({ qty_basis: 'AMOUNT', amount: '1000000' });
    expect(got.ok && 'qty' in got.fields).toBe(false);
    expect(amountOk('KR', '1000.5')).toBe(false);
    expect(amountOk('US', '1000.5')).toBe(true);
    expect(amountOk('US', '10.12345')).toBe(false);
    expect(amountOk('KR', '0')).toBe(false);
  });
  it('추가 매수 · 줄이기도 같은 기준을 싣는다(문이 그 로트 · 계좌의 가용으로 정함)', () => {
    const add = fieldsOf({ ...buy, add: true, basis: 'CASH_PCT', pctBp: 1000 }, 'SHADOW', null, false);
    expect(add).toEqual({ ok: true, kind: 'ADD', fields: { qty_basis: 'CASH_PCT', pct_bp: 1000, order_type: 'LIMIT', tif: 'DAY', limit_price: '71200' } });
    const reduce = fieldsOf({ ...buy, side: 'SELL', basis: 'CASH_PCT', pctBp: 5000 }, 'SHADOW', null, false);
    expect(reduce.ok && reduce.kind).toBe('REDUCE');
    expect(reduce.ok && reduce.fields.pct_bp).toBe(5000);
  });
  it('주문 문이 정한 수량은 영수증 sized 로 온다 — 다른 영수증은 null', () => {
    const base = {
      command_id: 'desk-1',
      kind: 'NEW_ENTRY',
      target: { kind: 'SYSTEM', id: 'KR-PAPER-1' },
      expected_revision: 3,
      reason: '눌림 진입',
      reason_blank_reason: null,
      asked_at: '2026-10-18T00:31:02.000000Z',
      phase: 'RECEIVED',
      in_flight: true,
      settled: false,
      ledger: null,
      ledger_blank_reason: '원장(human.sqlite)에 아직 행이 없음',
      door_error: null,
    };
    expect(parseReceiptData(base, '$').sized).toBeNull();
    const sized = {
      qty: '7',
      basis: 'CASH_PCT',
      pct_bp: 5000,
      price: '70000',
      capacity: { amount: '1000000', unit: 'KRW', source: 'SHADOW_LEDGER_CASH', as_of: '2026-10-18T00:30:00.000000Z' },
      cash_needed: '490074',
      sized_at: '2026-10-18T00:31:02.000000Z',
    };
    const got = parseReceiptData({ ...base, sized }, '$').sized;
    expect(got).toEqual({ ...sized, amount: null });
    expect(() => parseReceiptData({ ...base, sized: { ...sized, basis: 'SHARES' } }, '$')).toThrow();
  });
});

describe('전부 매도 = 청산, 줄이기 = 일부(리드 10-18 · sell_slot 4e02a8961)', () => {
  const reduce: Draft = { ...buy, side: 'SELL', qty: '3' };
  it('줄이기 100 % 는 보내지 않고 전부 매도로 안내 — 99 % 까지는 줄이기', () => {
    expect(fieldsOf({ ...reduce, basis: 'CASH_PCT', pctBp: 10000 }, 'SHADOW', null, false)).toEqual({ ok: false, why: SELL_ALL_HINT });
    const most = fieldsOf({ ...reduce, basis: 'CASH_PCT', pctBp: 9900 }, 'SHADOW', null, false);
    expect(most.ok && most.kind).toBe('REDUCE');
  });
  it('전부 매도는 청산 — 수량 · 기준을 싣지 않는다(러너가 판단 순간의 로트 전부)', () => {
    const exit = fieldsOf({ ...reduce, sellAll: true, basis: 'CASH_PCT', pctBp: 10000 }, 'SHADOW', null, false);
    expect(exit).toEqual({ ok: true, kind: 'EXIT', fields: { order_type: 'LIMIT', tif: 'DAY', limit_price: '71200' } });
  });
  it('주 수로 로트 전부 이상이면 전부 매도로 안내, 일부는 그대로', () => {
    expect(reduceWhy({ ...reduce, qty: '30' }, '30')).toBe(SELL_ALL_HINT);
    expect(reduceWhy({ ...reduce, qty: '29' }, '30')).toBeNull();
    expect(reduceWhy({ ...reduce, qty: '30', sellAll: true }, '30')).toBeNull();
    expect(reduceWhy({ ...reduce, basis: 'AMOUNT', amount: '99999999' }, '30')).toBeNull();
    expect(reduceWhy({ ...buy, qty: '30' }, '30')).toBeNull();
  });
});

describe('R 기준 수량(RISK_R — 주문 문은 받지 않아 미리보기의 주 수를 SHARES 로)', () => {
  const r: Draft = { ...buy, basis: 'RISK_R', rText: '0.5', qty: '' };
  it('미리보기가 정한 주 수를 qty(SHARES)로 싣고 qty_basis · r_bp 는 싣지 않는다', () => {
    const got = fieldsOf({ ...r, riskQty: '20' }, 'SHADOW', 'KR-005930', false);
    expect(got.ok && got.kind).toBe('NEW_ENTRY');
    expect(got.ok && got.fields.qty).toBe('20');
    expect(got.ok && ('qty_basis' in got.fields || 'r_bp' in got.fields || 'pct_bp' in got.fields)).toBe(false);
    const add = fieldsOf({ ...r, add: true, riskQty: '4' }, 'SHADOW', null, false);
    expect(add).toEqual({ ok: true, kind: 'ADD', fields: { qty: '4', order_type: 'LIMIT', tif: 'DAY', limit_price: '71200' } });
  });
  it('서버 주 수가 없거나 · R 형식이 틀리거나 · 매도면 보내지 않는다', () => {
    expect(fieldsOf({ ...r, riskQty: null }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf({ ...r, riskQty: '0' }, 'SHADOW', 'KR-005930', false).ok).toBe(false);
    expect(fieldsOf({ ...r, rText: '0', riskQty: '20' }, 'SHADOW', 'KR-005930', false)).toEqual({ ok: false, why: R_TEXT_WHY });
    expect(fieldsOf({ ...r, side: 'SELL', riskQty: '20' }, 'SHADOW', null, false).ok).toBe(false);
  });
  it('R 배수 글 → bp(정수 산술, 반올림 없음), 1–100000 밖은 null', () => {
    expect(rBpOf('0.5')).toBe(5000);
    expect(rBpOf('1.25')).toBe(12500);
    expect(rBpOf('10')).toBe(100000);
    expect(rBpOf('0.0001')).toBe(1);
    expect(rBpOf('10.0001')).toBeNull();
    expect(rBpOf('0')).toBeNull();
    expect(rBpOf('0.12345')).toBeNull();
    expect(rBpOf('-1')).toBeNull();
    expect(rBpOf('')).toBeNull();
  });
});

describe('호가 거리 확인 칸(confirm_deviation — 스위치 하나)', () => {
  it('스위치가 켜지면 체크한 확인만 싣고, 체크하지 않으면 칸이 없다', () => {
    for (const d of [buy, { ...buy, side: 'SELL' as const, qty: '3' }, { ...buy, side: 'SELL' as const, sellAll: true }, { ...buy, add: true }]) {
      const ticked = fieldsOf(d, 'SHADOW', 'KR-005930', false, true, true);
      expect(ticked.ok && ticked.fields.confirm_deviation).toBe(true);
      const unticked = fieldsOf(d, 'SHADOW', 'KR-005930', false, false, true);
      expect(unticked.ok && 'confirm_deviation' in unticked.fields).toBe(false);
    }
  });
  it('스위치가 꺼져 있으면(지금 서버 문은 모르는 칸을 거부) 체크해도 싣지 않는다 — 기본값이 그 스위치', () => {
    const off = fieldsOf(buy, 'SHADOW', 'KR-005930', false, true, false);
    expect(off.ok && 'confirm_deviation' in off.fields).toBe(false);
    const byDefault = fieldsOf(buy, 'SHADOW', 'KR-005930', false, true);
    expect(byDefault.ok && 'confirm_deviation' in byDefault.fields).toBe(SEND_CONFIRM_DEVIATION);
  });
});

describe('실거래 금액 재확인(D7 가 — 1억 원)', () => {
  it('주 수는 수량 × 지정가, 금액은 그 금액, 가용 % 는 서버 notional — 모르면 늘', () => {
    expect(needsAmountConfirm('SHADOW', { ...buy, qty: '10000' })).toBe(false);
    expect(needsAmountConfirm('LIVE', buy)).toBe(false);
    expect(needsAmountConfirm('LIVE', { ...buy, qty: '1405' })).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, market: 'US' })).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, basis: 'AMOUNT', amount: '99999999' })).toBe(false);
    expect(needsAmountConfirm('LIVE', { ...buy, basis: 'AMOUNT', amount: '100000000' })).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, basis: 'CASH_PCT', pctBp: 5000 })).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, basis: 'CASH_PCT', pctBp: 5000 }, '490000')).toBe(false);
    expect(needsAmountConfirm('LIVE', { ...buy, basis: 'CASH_PCT', pctBp: 5000 }, '150000000')).toBe(true);
    expect(needsAmountConfirm('LIVE', { ...buy, side: 'SELL', sellAll: true })).toBe(true);
  });
});

describe('호가 한 칸(서버 tick 으로만)', () => {
  const at = (size: string, aligned = true, down = '', up = '') => ({ size, aligned, down, up });
  it('단위 위면 ± 그 단위, 단위 밖이면 서버의 가까운 두 값', () => {
    expect(tickStep('71200', at('100'), 1)).toBe('71300');
    expect(tickStep('71200', at('100'), -1)).toBe('71100');
    expect(tickStep('71250', at('100', false, '71200', '71300'), 1)).toBe('71300');
    expect(tickStep('71250', at('100', false, '71200', '71300'), -1)).toBe('71200');
    expect(tickStep('412.5700', at('0.0100'), 1)).toBe('412.58');
    expect(tickStep('0.0001', at('0.0001'), -1)).toBeNull();
  });
  it('구간 경계에서 내리면 다음 답의 작은 단위로 고친다(국장 5만 원 · 미장 1달러)', () => {
    // 50,000 원(단위 100) − 100 = 49,900 — 아래 구간 단위는 50 이므로 바른 한 칸 = 49,950.
    expect(tickDownFix({ price: '50000', size: '100' }, { price: '49900', tick: at('50') })).toBe('49950');
    expect(tickDownFix({ price: '71200', size: '100' }, { price: '71100', tick: at('100') })).toBeNull();
    expect(tickDownFix({ price: '1.00', size: '0.0100' }, { price: '0.99', tick: at('0.0001') })).toBe('0.9999');
    // 다른 가격의 답(사람이 그 사이에 칸을 고침)은 고치지 않는다.
    expect(tickDownFix({ price: '50000', size: '100' }, { price: '48000', tick: at('50') })).toBeNull();
  });
  it('10진 산술은 정확히 — 끝 0 무관 비교', () => {
    expect(decimalStep('0.1', '0.2', 1)).toBe('0.3');
    expect(decimalStep('100', '100', -1)).toBeNull();
    expect(sameDecimal('412.5800', '412.58')).toBe(true);
    expect(sameDecimal('412.58', '412.5')).toBe(false);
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
    expect(addRuleWhy({ ...add, limit: '69000' }, lot)).toBeNull();
    expect(addRuleWhy({ ...add, limit: '68000' }, lot)).toContain('무효화선 68000');
    expect(addRuleWhy({ ...add, limit: '60000' }, { stop: null })).toBeNull();
    expect(addRuleWhy(buy, lot)).toBeNull();
  });
});

describe('가격 제한폭 · 정정 금액 재확인(리드 10-15)', () => {
  const band = { upper: '91000', lower: '49000' };
  it('지정가가 오늘 제한폭 밖이면 보내기 전에 그 까닭', () => {
    expect(bandWhy('91100', band)).toContain('상한가(91000) 위');
    expect(bandWhy('48900', band)).toContain('하한가(49000) 아래');
    expect(bandWhy('70000', band)).toBeNull();
    expect(bandWhy('99999', null)).toBeNull();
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
  it('실거래 계좌의 매도(모두 지정가)에만', () => {
    expect(restingSellNote('LIVE', { side: 'SELL' })).toBe(true);
    expect(restingSellNote('LIVE', { side: 'BUY' })).toBe(false);
    expect(restingSellNote('PAPER', { side: 'SELL' })).toBe(false);
    expect(restingSellNote(null, { side: 'SELL' })).toBe(false);
  });
});

describe('같은 종목 두 번째 진입의 무효화선(리드 10-15)', () => {
  it('보유 로트의 지금 손절(여럿이면 가장 높은 것) 이하면 그 까닭, 보유 없으면 러너 몫', () => {
    const lots = [{ stop: '68000' }, { stop: '69500' }, { stop: null }];
    expect(entryRuleWhy({ ...buy, limit: '69500' }, lots)).toContain('무효화선 69500');
    expect(entryRuleWhy({ ...buy, limit: '69600' }, lots)).toBeNull();
    expect(entryRuleWhy({ ...buy, limit: '60000' }, [])).toBeNull();
    expect(entryRuleWhy({ ...buy, add: true, limit: '60000' }, lots)).toBeNull();
    expect(entryRuleWhy({ ...buy, side: 'SELL', limit: '60000' }, lots)).toBeNull();
  });
});
