import { describe, expect, it } from 'vitest';
import cases from './__fixtures__/xbrl_dimension_cases.json';
import business from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_business_comparison_case.json';
import { parseXbrlDimensionRows, parseXbrlDimensionTable } from './xbrlDimension';

function records(name: string) {
  return structuredClone(cases.find((item) => item.name === name)!.records);
}

describe('SEC dimension facts from the Python producer', () => {
  it('accepts actual source declaration QNames and rejects reinterpreted concept/member identities', () => {
    const source = business.comparison.source_inputs.component.records;
    const parsed = parseXbrlDimensionRows(source);
    expect(parsed.map(row => row.proof?.value)).toEqual([120, 100]);
    for (const damage of ['concept', 'member', 'namespace', 'missing_binding', 'null']) {
      const input = structuredClone(source) as unknown as Record<string, any>[];
      const proof = input[0].xbrl_evidence;
      if (damage === 'concept') proof.qname_resolution.concept = '{urn:wrong}Revenue';
      if (damage === 'member') proof.qname_resolution.dimensions[0].member = '{urn:wrong}US';
      if (damage === 'namespace') proof.qname_resolution.bindings.test = 'urn:wrong';
      if (damage === 'missing_binding') delete proof.qname_resolution.bindings.test;
      if (damage === 'null') proof.qname_resolution = null;
      expect(() => parseXbrlDimensionRows(input)).toThrow();
    }
  });
  it('displays resolved currency and transformed amounts with exact source pairs', () => {
    const [usd] = parseXbrlDimensionRows(records('usd'));
    expect(usd.proof?.value).toBe(1234560);
    expect(usd.proof?.unit).toBe('USD');
    expect(usd.proof?.rawText).toBe('1,234.56');
    expect(usd.proof?.unitRef).toBe('currency');
    expect(usd.proof?.periodStart).toBe('2026-01-01');
    expect(usd.proof?.periodEnd).toBe('2026-03-31');
    expect(usd.proof?.dimensions).toEqual([
      { axis: 'test:GeographyAxis', member: 'country:US' },
      { axis: 'test:ProductAxis', member: 'test:WidgetMember' },
    ]);
    const [eur] = parseXbrlDimensionRows(records('eur'));
    expect(eur.proof?.value).toBe(-1234.56);
    expect(eur.proof?.unit).toBe('EUR');
  });

  it('keeps genuine zero, missing unit, nil and legacy evidence distinct', () => {
    expect(parseXbrlDimensionRows(records('zero'))[0].proof?.value).toBe(0);
    for (const name of ['nil', 'unknown_unit']) {
      const [row] = parseXbrlDimensionRows(records(name));
      expect(row.proof?.status).toBe('NOT_READY');
      expect(row.proof?.value).toBeNull();
      expect(row.proof?.reason).toBeTruthy();
    }
    expect(parseXbrlDimensionRows(records('legacy'))[0].proof).toBeNull();
  });

  it('reports the defective row while retaining the valid source row', () => {
    const invalid = records('eur');
    if (!('xbrl_evidence' in invalid[0])) throw new Error('producer proof missing');
    invalid[0].xbrl_evidence.document_sha256 = 'bad';
    const table = parseXbrlDimensionTable([...records('usd'), ...invalid]);
    expect(table.rows).toHaveLength(1);
    expect(table.rows[0].proof?.unit).toBe('USD');
    expect(table.defects).toHaveLength(1);
    expect(table.defects[0].id).toBe(invalid[0].record_id);
  });

  it.each(['amount', 'unit', 'namespace', 'clock', 'hash', 'period', 'period_start', 'missing_reason', 'excluded_usable_value'])('rejects inconsistent %s', (caseName) => {
    const input = records(caseName === 'missing_reason' || caseName === 'excluded_usable_value' ? 'nil' : 'usd');
    const row = input[0] as unknown as Record<string, any>;
    if (caseName === 'amount') row.metrics.find((metric: any) => metric.key === 'value').value = 1;
    if (caseName === 'unit') row.metrics.find((metric: any) => metric.key === 'value').unit = 'EUR';
    if (caseName === 'namespace') row.xbrl_evidence.unit_measures = ['{https://unknown.invalid}USD'];
    if (caseName === 'clock') row.xbrl_evidence.document_capture_status = 'OBSERVED';
    if (caseName === 'hash') row.xbrl_evidence.document_sha256 = 'wrong';
    if (caseName === 'period') row.period = '2026-02-28';
    if (caseName === 'period_start') row.metrics.find((metric: any) => metric.key === 'period_start').value = '2025-01-01';
    if (caseName === 'missing_reason') row.xbrl_evidence.exclusion_reason = null;
    if (caseName === 'excluded_usable_value') row.metrics.push({ key: 'value', value: 0, unit: 'USD' });
    expect(() => parseXbrlDimensionRows(input)).toThrow();
  });
});
