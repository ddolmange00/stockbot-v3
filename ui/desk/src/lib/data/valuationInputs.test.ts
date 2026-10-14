import { describe, expect, it } from 'vitest';
import fixture from '../../../../../rust/stock-analysis/tests/fixtures/valuation_input_cases.json';
import referenceFixture from '../../../../../rust/stock-analysis/tests/fixtures/reference_metadata_documents.json';
import { parseValuationInputs } from './valuationInputs';

type Json = Record<string, unknown>;
/**
 * The KR case as 8f's G4 stage 1 seals it (63dba594c): EPS/PER on the parent's TTM EPS, BPS/PBR on the controlling equity
 * over the listed shares less the treasury count retained beside them. Outcomes stay the fixture's (price 10,000).
 */
function g4(treasury: number): Json {
  const valuation = structuredClone(fixture.documents[0].valuation) as unknown as Json;
  const wrapper = valuation.input_receipt as Json;
  const receipt = wrapper.receipt as Json;
  const metrics = receipt.metrics as Record<string, Json>;
  const listed = (metrics.bps.inputs as Json[])[1];
  const ttm = { kind: 'STATEMENTS_TTM_EPS', field: 'eps', value: 0.02, label: '최근 4분기(2026년 2분기까지: FY2025 + 2026 H1 − 2025 H1, 지배 기본 EPS)', through: '2026-06-30', rule: 'FY(N-1) + YTD(N,q) - YTD(N-1,q), filed parent EPS' };
  metrics.eps = { ...metrics.eps, method: 'TTM_EPS', value: 0.02, state: 'OBSERVED', inputs: [ttm] };
  metrics.per = { ...metrics.per, method: 'PRICE_OVER_TTM_EPS', inputs: [ttm] };
  const equity = { kind: 'STATEMENTS_EQUITY_CONTROLLING', field: 'equity_controlling', value: 320, as_of: '2026-06-30', source: '지배기업 소유주지분 · 접수 1' };
  const held = { kind: 'STATEMENTS_TREASURY_SHARES', field: 'treasury_shares_common', value: treasury, as_of: '2026-06-30', source: '자기주식 보통주 · 접수 1' };
  metrics.bps = { ...metrics.bps, method: 'CONTROLLING_EQUITY_OVER_SHARES', inputs: [equity, listed, held] };
  metrics.pbr = { ...metrics.pbr, method: 'PRICE_OVER_BOOK_PER_SHARE', inputs: [equity, listed, held] };
  wrapper.source_utf8 = JSON.stringify(receipt);
  valuation.eps = 0.02;
  valuation.shares_outstanding = (listed.value as number) - treasury;
  valuation.shares_basis = 'COMMON_LISTED_LESS_TREASURY';
  return valuation;
}

describe('native valuation inputs', () => {
  it('retains reported weighted and outstanding share kinds and independent dates', () => {
    for (const document of referenceFixture.documents) {
      const view = parseValuationInputs(document.valuation);
      expect(view?.metrics.bps.value).toBe(40);
      expect(view?.metrics.bps.inputs[0].field_as_of).toBe('2025-06-30');
      expect(view?.metrics.bps.inputs[1].field_as_of).toBe('2025-09-30');
      expect(view?.metrics.bps.inputs[1].shares_basis).toBe(document.valuation.shares_basis);
      expect(() => parseValuationInputs({ ...document.valuation, shares_outstanding: 999 })).toThrow();
      expect(() => parseValuationInputs({ ...document.valuation, shares_basis: 'COMMON_LISTED' })).toThrow();
    }
  });
  it('reads actual native annual income and quarter equity separately', () => {
    const value = parseValuationInputs(fixture.documents[0].valuation);
    expect(value?.metrics.per.inputs[1].source_revision).toBe('dart-full:annual-income');
    expect(value?.metrics.pbr.inputs[1].source_revision).toBe('dart-full:quarter-equity');
    expect(value?.metrics.bps.inputs[1].shares_basis_state).toBe('NOT_PRESERVED_BY_REFERENCE_V1');
  });
  it('preserves currency/overflow/unknown-scope exclusions without zero filling', () => {
    for (const document of fixture.documents.slice(1)) {
      const reading = parseValuationInputs(document.valuation);
      expect(reading?.metrics.per.value).toBeNull();
      expect(reading?.metrics.per.state).toBe('NOT_READY');
      expect(reading?.metrics.per.reason).toBeTruthy();
    }
  });
  it('reads the G4 receipt: TTM parent EPS, controlling equity, listed shares less treasury', () => {
    const view = parseValuationInputs(g4(200));
    expect(view?.metrics.eps.method).toBe('TTM_EPS');
    expect(view?.metrics.per.inputs[0].label).toContain('지배 기본 EPS');
    expect(view?.metrics.bps.inputs.map((n) => n.kind)).toEqual(['STATEMENTS_EQUITY_CONTROLLING', 'REFERENCE_COLUMN', 'STATEMENTS_TREASURY_SHARES']);
    expect(view?.metrics.bps.inputs[2].value).toBe(200);
  });
  it('rejects a G4 denominator that is not the listed shares less the retained treasury count', () => {
    expect(() => parseValuationInputs({ ...g4(200), shares_outstanding: 1000 })).toThrow();
    expect(() => parseValuationInputs({ ...g4(200), shares_basis: 'COMMON_LISTED' })).toThrow();
    const broken = g4(200);
    const wrapper = broken.input_receipt as Json;
    const receipt = wrapper.receipt as { metrics: Record<string, { inputs: Json[] }> };
    receipt.metrics.bps.inputs[2].as_of = 'last quarter';
    wrapper.source_utf8 = JSON.stringify(receipt);
    expect(() => parseValuationInputs(broken)).toThrow();
  });
  it('keeps legacy unprovided receipts absent', () => {
    expect(parseValuationInputs({ per: 1 })).toBeNull();
  });
  it('rejects a display source or value that differs from the original', () => {
    const raw = structuredClone(fixture.documents[0].valuation) as unknown as Record<string, unknown>;
    raw.per = 123;
    expect(() => parseValuationInputs(raw)).toThrow();
    const projected = structuredClone(fixture.documents[0].valuation);
    projected.input_receipt.receipt.metrics.pbr.inputs[1].source_revision = 'annual-wrong';
    expect(() => parseValuationInputs(projected)).toThrow();
  });
});
