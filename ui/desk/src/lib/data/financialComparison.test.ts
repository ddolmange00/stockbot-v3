import { describe, expect, it } from 'vitest';
import source from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/financial_comparison_case.json';
import secFlows from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/sec_financial_flow_cases.json';
import { ContractError } from './guard';
import { parseFinancialComparison } from './financialComparison';
import { basisLabel, fiscalOrder, periodGroupKey } from '../pages/analysis/financialView';

const reading = () => structuredClone(source.research_document.financial_comparison);

describe('생산자의 분기·TTM 연구 계산', () => {
  it('실제 SEC 생산자 표본 10개의 계정별 기간·배제·원 지문을 그대로 읽는다', () => {
    for (const fixture of secFlows.cases) {
      const wire = fixture.research_document.financial_comparison;
      const result = parseFinancialComparison(wire);
      expect(result?.input_receipts).toEqual(wire.input_receipts);
      const row = result?.input_receipts.find((input) => input.fiscal_year === 2025 && input.fiscal_quarter === 2);
      expect(row?.flow_receipt_source).toBeTruthy();
      if (fixture.name === 'capex-ytd') {
        expect((row?.flow_periods as Record<string, Record<string, unknown>>).operating_cash_flow.basis).toBe('QUARTER_3M');
        expect((row?.flow_periods as Record<string, Record<string, unknown>>).capital_expenditure.basis).toBe('YTD_CUMULATIVE');
        expect((row?.flow_derivations as Record<string, Record<string, unknown>>).free_cash_flow.reason).toBe('FLOW_DURATION_MISMATCH');
      }
      if (fixture.name === 'genuine-zero') expect((row?.values as Record<string, unknown>).operating_cash_flow).toBe(0);
      if (fixture.name === 'eps-ytd') expect((row?.flow_periods as Record<string, Record<string, unknown>>).eps.reason).toBe('EPS_DENOMINATOR_NOT_ADDITIVE');
    }
  });
  it('새 원입력 참조·판본·누적 EPS·결손·파생 이유 변조를 거부한다', () => {
    const fixture = secFlows.cases.find((fixture) => fixture.name === 'eps-ytd')!;
    for (const kind of ['path', 'sha', 'rule', 'basis', 'eps', 'reason']) {
      const wire = structuredClone(fixture.research_document.financial_comparison) as unknown as Record<string, unknown>;
      const row = (wire.input_receipts as Record<string, unknown>[]).find((input) => input.fiscal_year === 2025 && input.fiscal_quarter === 2)!;
      if (kind === 'path') (row.flow_receipt_source as Record<string, unknown>).path = '/wrong';
      if (kind === 'sha') (row.flow_receipt_source as Record<string, unknown>).sha256 = 'bad';
      if (kind === 'rule') wire.rule_version = 'financial-comparison.v1.fiscal_flow_receipts';
      if (kind === 'basis') (row.flow_periods as Record<string, Record<string, unknown>>).eps.basis = 'UNKNOWN_NORMAL';
      if (kind === 'eps') (row.flow_periods as Record<string, Record<string, unknown>>).eps.value = 2.5;
      if (kind === 'reason') (row.flow_derivations as Record<string, Record<string, unknown>>).free_cash_flow.reason = 'unverified';
      expect(() => parseFinancialComparison(wire)).toThrow(ContractError);
    }
  });
  it('Python 생산자 값을 그대로 읽고 실제 0·결손·원입력을 보존한다', () => {
    const result = parseFinancialComparison(reading());
    expect(result?.groups[0].ttm.revenue.value).toBe(1600);
    expect(result?.groups[0].quarters[3].metrics.interest_paid.value).toBe(0);
    expect(result?.groups[0].ttm.free_cash_flow.value).toBeNull();
    expect(result?.groups[0].ttm.free_cash_flow.reason).toBe('FOUR_CONSECUTIVE_FISCAL_QUARTERS_REQUIRED');
    expect(result?.input_receipts).toHaveLength(6);
  });
  it('SEC 영수증 규칙 v2·v3 둘 다 읽고 모르는 판본은 거부한다(8f 855e201ef)', () => {
    const fixture = secFlows.cases.find((fixture) => fixture.name === 'eps-ytd')!;
    for (const [version, ok] of [['sec-financial-flow.v3.fiscal_calendar_yoy', true], ['sec-financial-flow.v4.future', false]] as const) {
      const wire = structuredClone(fixture.research_document.financial_comparison) as unknown as Record<string, unknown>;
      for (const row of wire.input_receipts as Record<string, unknown>[]) {
        if (row.flow_receipt_source) (row.flow_receipt_source as Record<string, unknown>).rule_version = version;
      }
      if (ok) expect(() => parseFinancialComparison(wire)).not.toThrow();
      else expect(() => parseFinancialComparison(wire)).toThrow(ContractError);
    }
  });
  it('미지원 정책·불리언 금액·충족으로 바뀐 결손을 정상으로 표시하지 않는다', () => {
    const policy = reading(); policy.rule_version = 'future';
    expect(() => parseFinancialComparison(policy)).toThrow(ContractError);
    const amount = reading(); (amount.groups[0].ttm.revenue as unknown as { value: unknown }).value = true;
    expect(() => parseFinancialComparison(amount)).toThrow(ContractError);
    const missing = reading(); missing.groups[0].ttm.free_cash_flow.status = 'READY';
    expect(() => parseFinancialComparison(missing)).toThrow(ContractError);
  });
  it('보고 순서에 의존하지 않고 선언 회계연도·분기로 정렬하고 범위/통화/단위를 분리한다', () => {
    const rows = [{ fiscal_year: 2027, fiscal_quarter: 2 }, { fiscal_year: 2026, fiscal_quarter: 3 }, { fiscal_year: 2027, fiscal_quarter: 1 }];
    expect(rows.sort(fiscalOrder).map((row) => [row.fiscal_year, row.fiscal_quarter])).toEqual([[2026, 3], [2027, 1], [2027, 2]]);
    const base = { statement_scope: 'CONSOLIDATED', currency: 'KRW', unit: 1 };
    for (const change of [{ statement_scope: 'SEPARATE' }, { currency: 'USD' }, { unit: 1000 }]) expect(periodGroupKey({ ...base, ...change })).not.toBe(periodGroupKey(base));
    expect(basisLabel('')).toBe('기간 미확인'); expect(basisLabel('YTD_CUMULATIVE')).toBe('연초 누적');
  });
  it('중복·누락·기준 분기 불일치를 네 연속 분기로 표시하지 않는다', () => {
    for (const kind of ['duplicate', 'gap', 'anchor']) {
      const broken = reading();
      if (kind === 'duplicate') broken.groups[0].quarters[1] = structuredClone(broken.groups[0].quarters[0]);
      else if (kind === 'gap') broken.groups[0].quarters[0].fiscal_year -= 1;
      else broken.groups[0].anchor.fiscal_year += 1;
      expect(() => parseFinancialComparison(broken)).toThrow(ContractError);
    }
    const duplicate = reading(); duplicate.groups.push(structuredClone(duplicate.groups[0]));
    expect(() => parseFinancialComparison(duplicate)).toThrow(ContractError);
  });
});
