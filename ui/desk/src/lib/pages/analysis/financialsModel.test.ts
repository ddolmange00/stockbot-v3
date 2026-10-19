/**
 * 실적·밸류 재무 배치(정민님 10-19) — 한 칸의 값은 서버 원천 하나에서만: 연간 = 기간 행, 분기 = 생산자 3개월(없으면 3개월 기준 행 값만),
 * TTM = 생산자 TTM. 화면이 누적을 3개월로 바꾸거나 비율을 만들지 않는다.
 */
import { describe, expect, it } from 'vitest';
import type { FinancialGroup, FinancialMetric } from '../../data/financialComparison';
import { annualCols, cellOf, cellText, quarterCols, STATEMENT_ROWS, ttmCol } from './financialsModel';

const ready = (value: number): FinancialMetric => ({ value, status: 'READY', reason: null, method: 'DECLARED_QUARTER' });
const notReady = (reason: string): FinancialMetric => ({ value: null, status: 'NOT_READY', reason, method: null });
const flows = (v: number) => ({ revenue: ready(v), operating_profit: ready(v / 2), net_income: ready(v / 3), operating_cash_flow: ready(v / 4), free_cash_flow: notReady('INPUT_MISSING'), interest_paid: ready(1) });
const span = (start: string, end: string) => ({ fields: { revenue: { start, end, basis: 'X' } } });

const rows = [
  { period: '2026 FY', period_type: 'ANNUAL', fiscal_year: 2026, fiscal_quarter: null, currency: 'USD', unit: 1, statement_scope: 'CONSOLIDATED', revenue: 215.9e9, gross_margin_pct: 71.1, eps_blank_reason: { text: '계정 행 없음' }, flow_receipt: span('2025-01-27', '2026-01-25') },
  { period: '2025 FY', period_type: 'ANNUAL', fiscal_year: 2025, fiscal_quarter: null, currency: 'USD', unit: 1, statement_scope: 'CONSOLIDATED', revenue: 130.5e9, flow_receipt: span('2024-01-29', '2025-01-26') },
  { period: '2026 3Q', period_type: 'QUARTERLY', fiscal_year: 2026, fiscal_quarter: 3, currency: 'USD', unit: 1, statement_scope: 'CONSOLIDATED', revenue: 57e9, gross_margin_pct: 73.4, income_basis: 'QUARTER_3M', cash_flow_basis: 'QUARTER_3M', flow_receipt: span('2025-07-28', '2025-10-26') },
  { period: '2026 2Q', period_type: 'QUARTERLY', fiscal_year: 2026, fiscal_quarter: 2, currency: 'USD', unit: 1, statement_scope: 'CONSOLIDATED', revenue: 46.7e9, operating_cash_flow: 99e9, income_basis: 'QUARTER_3M', cash_flow_basis: 'YTD_CUMULATIVE', flow_receipt: span('2025-04-28', '2025-07-27') },
];
const group: FinancialGroup = {
  statement_scope: 'CONSOLIDATED',
  currency: 'USD',
  output_unit: 1,
  anchor: { fiscal_year: 2026, fiscal_quarter: 4 },
  quarters: [
    { fiscal_year: 2026, fiscal_quarter: 3, metrics: flows(57e9) },
    { fiscal_year: 2026, fiscal_quarter: 4, metrics: flows(68.1e9) },
  ],
  ttm: flows(200e9),
  ratios: { cash_conversion: ready(1.3), free_cash_flow_margin_pct: notReady('COMPARABLE_TTM_INPUTS_MISSING'), operating_margin_pct: ready(55.2) },
};
const row = (key: string) => STATEMENT_ROWS.find((r) => r.key === key)!;

describe('financials layout model', () => {
  it('annual columns oldest first with fiscal label and calendar months', () => {
    const cols = annualCols(rows);
    expect(cols.map((c) => [c.label, c.months])).toEqual([
      ['FY2025', '24.02–25.01'],
      ['FY2026', '25.02–26.01'],
    ]);
    expect(cellOf('ANNUAL', cols[1], row('revenue'), group).value).toBe(215.9e9);
    // 빈칸 = 서버 사유.
    expect(cellOf('ANNUAL', cols[1], row('eps'), group)).toEqual({ value: null, reason: '계정 행 없음', method: null });
    // 생산자 TTM 비율은 연간 보기에 없다.
    expect(cellOf('ANNUAL', cols[1], row('operating_margin_pct'), group).value).toBeNull();
  });

  it('quarter columns merge period rows with the producer quarters (Q4 from the comparison)', () => {
    const cols = quarterCols(rows, group, 6);
    expect(cols.map((c) => [c.label, c.months])).toEqual([
      ['FY2026 Q2', '25.05–07'],
      ['FY2026 Q3', '25.08–10'],
      ['FY2026 Q4', '25.11–26.01'],
    ]);
    // 생산자 3개월 금액이 있으면 그것.
    expect(cellOf('QUARTER', cols[2], row('revenue'), group).value).toBe(68.1e9);
    expect(cellOf('QUARTER', cols[2], row('free_cash_flow'), group).reason).toBe('원 계정 금액 없음');
    // 생산자 분기가 없으면 3개월 기준 행 값만 — 누적 현금흐름은 비운다.
    expect(cellOf('QUARTER', cols[0], row('revenue'), group).value).toBe(46.7e9);
    expect(cellOf('QUARTER', cols[0], row('operating_cash_flow'), group)).toEqual({ value: null, reason: '원 값 기준 연초 누적 — 3개월 금액 없음', method: null });
    // 4분기는 기간 행이 없다 — 비율 칸은 사유와 함께 빈칸.
    expect(cellOf('QUARTER', cols[2], row('gross_margin_pct'), group)).toEqual({ value: null, reason: '이 분기 재무 행 없음', method: null });
  });

  it('TTM column = producer TTM flows and ratios only', () => {
    const col = ttmCol(rows, group)!;
    expect(col.label).toBe('TTM');
    expect(col.months).toBe('25.08–26.01');
    expect(cellOf('TTM', col, row('revenue'), group).value).toBe(200e9);
    expect(cellOf('TTM', col, row('operating_margin_pct'), group).value).toBe(55.2);
    expect(cellOf('TTM', col, row('free_cash_flow_margin_pct'), group).reason).toBe('같은 기간의 TTM 분자·분모 부족');
    expect(cellOf('TTM', col, row('gross_margin_pct'), group).value).toBeNull();
    expect(ttmCol(rows, null)).toBeNull();
  });

  it('cell text', () => {
    expect(cellText('money', 68.1e9, 'USD', 1)).toBe('$68.1B');
    expect(cellText('money', 79.1e12, 'KRW', 1, true)).toBe('79.1조');
    expect(cellText('money', 216.3e9, 'USD', 1, true)).toBe('216B');
    expect(cellText('money', 81.54e9, 'USD', 1, true)).toBe('81.5B');
    expect(cellText('money', -1.2e9, 'USD', 1, true)).toBe('−1.2B');
    expect(cellText('money', 999.7e9, 'USD', 1, true)).toBe('1T');
    expect(cellText('money', 830e6, 'USD', 1, true)).toBe('830M');
    expect(cellText('money', 4.3e12, 'KRW', 1, true)).toBe('4.3조');
    expect(cellText('money', 162.4e9, 'KRW', 1, true)).toBe('1,624억');
    expect(cellText('money', 9999.7e8, 'KRW', 1, true)).toBe('1조');
    expect(cellText('money', 5, 'KRW', 1000)).toBe('5 ×1000');
    expect(cellText('pct', 71.06, 'USD', 1)).toBe('71.1%');
    expect(cellText('money', null, 'USD', 1)).toBe('—');
  });
});
