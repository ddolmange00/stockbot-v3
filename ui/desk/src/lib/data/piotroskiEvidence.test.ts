import { describe, expect, it } from 'vitest';
import fixture from '../../../../../rust/stock-analysis/tests/fixtures/piotroski_account_period_documents.json';
import { parsePiotroskiEvidence, piotroskiBasisLabel } from './piotroskiEvidence';

describe('producer annual account evidence', () => {
  it('reads actual native exclusions with both original period pins', () => {
    const aligned = parsePiotroskiEvidence(fixture.documents[0].piotroski)!;
    expect(aligned.missing.size).toBe(0);
    const mismatch = parsePiotroskiEvidence(fixture.documents[1].piotroski)!;
    expect([...mismatch.missing]).toEqual(['cfo_gt_ni']);
    expect(mismatch.reasons.get('cfo_gt_ni')).toBe('CFO_NET_INCOME_ANNUAL_PERIOD_MISMATCH');
    expect(mismatch.currentPin).not.toBe(mismatch.priorPin);
    expect(mismatch.basis).toBe('REPORTED_ACCOUNT_DURATIONS');
    expect(piotroskiBasisLabel(parsePiotroskiEvidence(fixture.documents[3].piotroski)!.basis)).toContain('한쪽');
  });
  it('preserves genuine false, missing and old unpreserved metadata separately', () => {
    const zero = parsePiotroskiEvidence(fixture.documents[2].piotroski)!;
    expect(zero.components.find(([name]) => name === 'cfo_positive')?.[1]).toBe(false);
    expect(zero.missing.size).toBe(0);
    const raw = { ...fixture.documents[0].piotroski } as Record<string, unknown>;
    for (const name of ['rule_version', 'period_basis', 'component_reasons', 'prior_fundamentals_revision']) delete raw[name];
    expect(parsePiotroskiEvidence(raw)?.basis).toBe('LEGACY_UNVERIFIED_ACCOUNT_PERIODS');
    expect(parsePiotroskiEvidence(raw)?.priorPin).toBeNull();
  });
  it.each(['coverage', 'reasons', 'boolean', 'pin', 'duplicate', 'unknown-rule'])('rejects corrupted %s', (kind) => {
    const raw = structuredClone(fixture.documents[1].piotroski) as unknown as Record<string, unknown>;
    if (kind === 'coverage') raw.coverage = 9;
    if (kind === 'reasons') raw.component_reasons = [];
    if (kind === 'boolean') (raw.components as unknown[][])[0][1] = 'false';
    if (kind === 'pin') raw.prior_fundamentals_revision = null;
    if (kind === 'duplicate') (raw.component_reasons as unknown[]).push((raw.component_reasons as unknown[])[0]);
    if (kind === 'unknown-rule') raw.rule_version = 'unsupported';
    expect(() => parsePiotroskiEvidence(raw)).toThrow();
  });
});
