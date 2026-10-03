import { describe, expect, it } from 'vitest';
import fixture from '../../../../../rust/stock-analysis/tests/fixtures/valuation_input_cases.json';
import referenceFixture from '../../../../../rust/stock-analysis/tests/fixtures/reference_metadata_documents.json';
import { parseValuationInputs } from './valuationInputs';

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
