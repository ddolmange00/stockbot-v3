/**
 * 회계 기간 이름 · 달력 달(정민님 10-19 — NVDA "FY2027 Q1" 이 26년 2–4월인 줄 몰랐다). 날짜는 서버 영수증 것만 쓴다.
 */
import { describe, expect, it } from 'vitest';
import { fiscalLabel, monthsLabel, periodSpan, quarterSpan, blankText } from './financialView';

const row = (period_type: string, fiscal_year: number, fiscal_quarter: number | null, start: string | null, end: string | null) => ({
  period_type,
  fiscal_year,
  fiscal_quarter,
  flow_receipt: end ? { fields: { revenue: { start, end, basis: period_type === 'ANNUAL' ? 'ANNUAL' : 'QUARTER_3M' } } } : null,
});

describe('fiscal period labels', () => {
  it('names the fiscal period', () => {
    expect(fiscalLabel(2027, 1)).toBe('FY2027 Q1');
    expect(fiscalLabel(2026, null)).toBe('FY2026');
  });

  it('months covered by a 52/53-week quarter and year', () => {
    expect(monthsLabel({ start: '2026-01-26', end: '2026-04-26' })).toBe('26.02–04');
    expect(monthsLabel({ start: '2025-01-27', end: '2026-01-25' })).toBe('25.02–26.01');
    expect(monthsLabel({ start: '2026-01-01', end: '2026-03-31' })).toBe('26.01–03');
    expect(monthsLabel({ start: null, end: '2026-01-25' })).toBe('~26.01.25');
    expect(monthsLabel(null)).toBeNull();
  });

  it('reads the span from the row receipt, none for a row without one', () => {
    expect(periodSpan(row('QUARTERLY', 2027, 1, '2026-01-26', '2026-04-26'))).toEqual({ start: '2026-01-26', end: '2026-04-26' });
    expect(periodSpan(row('QUARTERLY', 2026, 1, null, null))).toBeNull();
  });

  it('Q4 without its own row spans Q3 end + 1 day to the annual end', () => {
    const rows = [row('ANNUAL', 2026, null, '2025-01-27', '2026-01-25'), row('QUARTERLY', 2026, 3, '2025-07-28', '2025-10-26')];
    expect(quarterSpan(rows, 2026, 4)).toEqual({ start: '2025-10-27', end: '2026-01-25' });
    expect(monthsLabel(quarterSpan(rows, 2026, 4))).toBe('25.11–26.01');
    expect(quarterSpan(rows, 2026, 2)).toBeNull();
  });

  it('server blank reason text, string or object', () => {
    expect(blankText({ eps_blank_reason: { code: 'X', text: '계정 행 없음' } }, 'eps')).toBe('계정 행 없음');
    expect(blankText({ eps_blank_reason: '없음' }, 'eps')).toBe('없음');
    expect(blankText({}, 'eps')).toBeNull();
  });
});
