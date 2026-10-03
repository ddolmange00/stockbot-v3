import { describe, expect, it } from 'vitest';
import fixture from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_business_surface_case.json';
import { parseCompanyBusinessComparison } from './companyBusinessComparison';
import { parseCompanyMacroReview } from './companyMacroReview';
import legacy from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_macro_research_cases.json';

type Capture = { surface_document: any; cases: { name: string; surface_document: any }[] };
const captured = fixture as unknown as Capture;
const sourceId = fixture.analysis_document.analysis_id, cutoff = fixture.analysis_document.pit_cutoff;
const read = (value: unknown) => parseCompanyBusinessComparison(value, sourceId, cutoff)!;
const raw = (name: string) => structuredClone(captured.cases.find(c => c.name === name)!.surface_document);

describe('실제 Python 생산→Rust 재검산→사업 공시 조회', () => {
  it('생산자 16개 사례의 상태·수치·원문 근거를 계산 없이 읽는다', () => {
    for (const c of captured.cases) {
      const view = read(c.surface_document);
      expect(view.status).toBe(c.surface_document.status);
      expect(view.rows.map(r => [r.current, r.prior, r.change, r.yoy])).toEqual(c.surface_document.rows.map((r: any) => [r.current_value, r.prior_value, r.change, r.yoy_pct]));
      expect(view.sourceHash).toBe(c.surface_document.source_input_sha256);
    }
    expect(read(raw('normal')).rows[0]).toMatchObject({ current: 120, prior: 100, change: 20, yoy: 20 });
    expect(read(raw('genuine-zero')).rows[0]).toMatchObject({ current: 0, change: -100, yoy: -100 });
    expect(read(raw('unusable-current')).rows[0]).toMatchObject({ current: null, change: null, yoy: null, reason: 'RETAINED_INTERVAL_HAS_UNUSABLE_OBSERVATION' });
    for (const name of ['zero-prior', 'negative-prior']) expect(read(raw(name)).rows[0].yoyReason).toBe('NONPOSITIVE_PRIOR_DENOMINATOR');
    expect(read(raw('percent-overflow')).rows[0].yoyReason).toBe('NONFINITE_PERCENT_CHANGE');
    expect(read(raw('stale')).coverage?.excluded).toBe(2);
    expect(read(raw('missing-source')).coverage).toBeNull();
  });
  it('연구 기준·원문 위치·접수 원시 시각을 보존하고 기존 판본의 부재를 정상으로 채우지 않는다', () => {
    const parsed = parseCompanyMacroReview(captured.surface_document)!;
    expect(parsed.business?.rows[0].currentRecords[0]).toMatchObject({ context: 'C1', locator: 'line:10|column:24' });
    expect(parsed.review?.candidateStatus).toBe('NOT_EVALUATED_STRATEGY_JOIN_REQUIRED');
    expect(parsed.review?.effectStatus).toBe('NOT_EVALUATED_EXPOSURES_REQUIRED');
    const offset = read(raw('non-utc-acceptance')).rows[0].currentRecords[0];
    expect(offset.acceptedRaw).toBe('2026-04-30T08:00:00-04:00');
    expect(offset.acceptedAt).toBe('2026-04-30T12:00:00+00:00');
    expect(parseCompanyMacroReview(legacy.cases[0].surface_document)?.business).toBeNull();
    expect(parseCompanyBusinessComparison(undefined, sourceId, cutoff)).toBeNull();
  });
  it('권한·분모·유한 수량·원 기록 연결·미래 시각 위반을 정상 값으로 표시하지 않는다', () => {
    for (const mutate of [
      (r: any) => { r.trade_weight = 1; },
      (r: any) => { r.validation_scope = 'STOCK_ELIGIBILITY'; },
      (r: any) => { r.source_analysis_id = 'other'; },
      (r: any) => { r.coverage.source_records = 0; },
      (r: any) => { r.rows[0].current_value = Number.NaN; },
      (r: any) => { r.rows[0].current_value = null; },
      (r: any) => { r.rows[0].prior_records = []; },
      (r: any) => { r.rows[0].current_records[0].record_sha256 = '0'.repeat(64); },
      (r: any) => { r.rows[0].current_records[0].accepted_at_utc = '2099-01-01T00:00:00Z'; },
      (r: any) => { r.rows[0].current_records[0].source_url = 'https://sec.gov.attacker.test/a'; },
      (r: any) => { r.dispositions.push(r.dispositions[0]); },
    ]) { const value = raw('normal'); mutate(value); expect(() => read(value)).toThrow(); }
    const unavailable = raw('unusable-current'); unavailable.rows[0].change = 0;
    expect(() => read(unavailable)).toThrow();
    const noMacro = structuredClone(captured.surface_document);
    Object.assign(noMacro, { status: 'NOT_READY', macro_review: null });
    expect(() => parseCompanyMacroReview(noMacro)).toThrow();
  });
});
