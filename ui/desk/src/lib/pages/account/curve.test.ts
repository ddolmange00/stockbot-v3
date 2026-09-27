/**
 * 계좌 성장곡선 표시 규칙 — 값 없는 날은 null(0 선 금지) + 사유, 출처·공백은 날 수로 묶는다.
 */
import { describe, expect, it } from 'vitest';
import { basisSummary, chartPoints, gapSummary, marketDays } from './view';

const days = marketDays([
  { date: '2026-09-22', value: '2000000', basis: 'MARKET_SAMPLE', change: null, blank_reason: null },
  { date: '2026-09-23', value: null, basis: 'NOT_RECORDED', change: null, blank_reason: '기록 전 표본' },
  { date: '2026-09-24', value: '1400000', basis: 'CASH_ONLY', change: '-600000', blank_reason: null },
  { date: '2026-09-25', value: null, basis: 'NOT_RECORDED', change: null, blank_reason: '기록 전 표본' },
]);
const word = (code: string) => ({ MARKET_SAMPLE: '표본', CASH_ONLY: '예수금' })[code] ?? code;

describe('성장곡선 점', () => {
  it('값 없는 날은 y null(선이 끊김) + 사유, 직전 대비는 서버 값', () => {
    const pts = chartPoints(days, word);
    expect(pts.map((p) => p.y)).toEqual([2000000, null, 1400000, null]);
    expect(pts[1].note).toBe('기록 전 표본');
    expect(pts[2]).toMatchObject({ delta: -600000, note: '예수금' });
  });

  it('공백·출처는 날 수로 묶는다', () => {
    expect(gapSummary(days)).toEqual({ count: 2, reasons: ['2일 — 기록 전 표본'] });
    expect(basisSummary(days, word)).toEqual(['표본 1일', '예수금 1일']);
  });
});
