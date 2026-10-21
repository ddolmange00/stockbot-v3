/**
 * 줄 기반 주문 창의 주문 칸(T2 계약 10-19) — 한 차수면 옛 칸(새 서버도 한 차수로 받음), 아니면 `legs` · `stop_lines` · `tp_lines` ·
 * `invalidation_line`. LOT_LINES 는 바뀐 블록만. 형식과 단순한 줄 규칙만 화면이 먼저 말한다(나머지는 서버 문).
 */
import { describe, expect, it } from 'vitest';
import { lineBuyFieldsOf, lotLinesFieldsOf, needsAmountConfirmLines, simpleBuy, type LineText } from './orderTicket';

const L = (price: string, qty: string): LineText => ({ price, qty });
const base = {
  market: 'KR' as const,
  venue: 'KIS_PAPER' as const,
  tif: 'DAY' as const,
  instrumentId: 'KR:000660',
  add: false,
  tps: [] as LineText[],
  invalidation: null,
  playbook: 'none' as const,
  confirmHighValue: false,
  confirmDeviation: false,
};

describe('줄 기반 매수 칸', () => {
  it('한 차수 · 손절 한 줄(수량 = 차수) · 익절 0–1 줄 · 무효 없음 = 옛 칸으로', () => {
    expect(simpleBuy({ add: false, legs: [L('265500', '30')], stops: [L('255500', '30')], tps: [], invalidation: null })).toBe(true);
    expect(simpleBuy({ add: false, legs: [L('265500', '30')], stops: [L('255500', '20'), L('257000', '10')], tps: [], invalidation: null })).toBe(false);
    expect(simpleBuy({ add: false, legs: [L('265500', '6'), L('262000', '12')], stops: [L('255500', '18')], tps: [], invalidation: null })).toBe(false);
    expect(simpleBuy({ add: false, legs: [L('265500', '30')], stops: [L('255500', '30')], tps: [], invalidation: '257000' })).toBe(false);
    expect(simpleBuy({ add: true, legs: [L('265500', '30')], stops: [], tps: [], invalidation: null })).toBe(true);
  });

  it('신규 = NEW_ENTRY 의 legs · stop_lines · tp_lines · invalidation_line · playbook', () => {
    const f = lineBuyFieldsOf({
      ...base,
      legs: [L('265,500', '6'), L('262000', '12'), L('259500', '12')],
      stops: [L('255500', '30')],
      tps: [L('276500', '20')],
      invalidation: '257000',
      playbook: 'PB_PULL',
    });
    expect(f).toEqual({
      ok: true,
      kind: 'NEW_ENTRY',
      fields: {
        instrument_id: 'KR:000660',
        side: 'BUY',
        order_type: 'LIMIT',
        tif: 'DAY',
        legs: [L('265500', '6'), L('262000', '12'), L('259500', '12')],
        stop_lines: [L('255500', '30')],
        tp_lines: [L('276500', '20')],
        invalidation_line: '257000',
        playbook: 'PB_PULL',
      },
    });
  });

  it('추가 = ADD 의 legs 만(손절 · 익절은 로트의 것)', () => {
    const f = lineBuyFieldsOf({ ...base, add: true, legs: [L('70000', '5'), L('69000', '5')], stops: [] });
    expect(f).toEqual({ ok: true, kind: 'ADD', fields: { order_type: 'LIMIT', tif: 'DAY', legs: [L('70000', '5'), L('69000', '5')] } });
  });

  it('형식과 단순한 줄 규칙은 먼저 말한다', () => {
    const why = (o: Partial<Parameters<typeof lineBuyFieldsOf>[0]>) => {
      const f = lineBuyFieldsOf({ ...base, legs: [L('100', '10')], stops: [L('90', '10')], ...o });
      return f.ok ? null : f.why;
    };
    expect(why({ legs: [L('100', '10'), L('101', '10')], stops: [L('90', '20')] })).toBe('차수는 내려가게');
    expect(why({ stops: [L('90', '5')] })).toBe('손절 수량 합 = 매수 합계');
    expect(why({ stops: [L('90', '5'), L('91', '5')], playbook: 'PB_BRK' })).toBe('관리(눌림목 · 돌파) 로트는 손절 한 줄');
    expect(why({ tps: [L('120', '11')] })).toBe('익절 수량 합 ≤ 매수 합계');
    expect(why({ legs: [L('100', '1.5')] })).toContain('수량');
    expect(why({ instrumentId: null })).toContain('러너 종목 표');
    expect(why({})).toBeNull();
  });

  it('실거래 금액 확인 — 국장 차수 금액 합 1억 원 이상 · 미장은 늘', () => {
    expect(needsAmountConfirmLines('LIVE', 'KR', [L('50000', '1000'), L('49000', '1000')])).toBe(false);
    expect(needsAmountConfirmLines('LIVE', 'KR', [L('50000', '1000'), L('50000', '1000')])).toBe(true);
    expect(needsAmountConfirmLines('LIVE', 'US', [L('10', '1')])).toBe(true);
    expect(needsAmountConfirmLines('PAPER', 'KR', [L('1', 'x')])).toBe(false);
  });
});

describe('LOT_LINES 칸', () => {
  it('바뀐 블록만 — 손절 줄 바꿈 · 익절 [] = 모두 지움 · 무효 지움 = NONE', () => {
    expect(lotLinesFieldsOf({ stops: [L('69100', '30'), L('71000', '30')], tps: null, invalidation: undefined, lineQty: 60 })).toEqual({ ok: true, fields: { stop_lines: [L('69100', '30'), L('71000', '30')] } });
    expect(lotLinesFieldsOf({ stops: null, tps: [], invalidation: null, lineQty: 60 })).toEqual({ ok: true, fields: { tp_lines: [], invalidation_line: 'NONE' } });
    expect(lotLinesFieldsOf({ stops: [L('69100', '50')], tps: null, invalidation: undefined, lineQty: 60 })).toEqual({ ok: false, why: '손절 수량 합 = 보유 60주' });
    expect(lotLinesFieldsOf({ stops: null, tps: null, invalidation: undefined, lineQty: 60 })).toEqual({ ok: false, why: '바꾼 줄 없음' });
  });
});
