import { describe, expect, it } from 'vitest';
import fixture from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_candidate_research_cases.json';
import { parseCompanyMacroReview } from './companyMacroReview';
import { parseCompanyCandidateReview } from './companyCandidateReview';

describe('실제 생산자 → 저장 연구 → Rust 원 후보 관찰 조건', () => {
  it('두 원 시나리오의 확인·무효화·만료와 원 가격 기준 거리를 그대로 읽는다', () => {
    const row = fixture.cases.find(c => c.name === 'observed')!;
    const parsed = parseCompanyMacroReview(row.surface_document)!.candidate!;
    expect(parsed.status).toBe('RECORDED_SCENARIO_CONDITIONS');
    expect(parsed.outcomes).toHaveLength(2);
    expect(parsed.outcomes[0].distance).toBeCloseTo(10.);
    expect(parsed.price).toBe(100);
    expect(parsed.outcomes[0].confirmation.map(p => p.id)).toEqual(
      row.research_document.macro_review.candidate_review.outcomes[0].scenario.confirmation.map(p => p.predicate_id));
    expect(parsed.outcomes[0].timeout.id).toBe('scenario_not_expired');
    expect(parsed).toMatchObject({ supplied: 1, exact: 1, shown: 2, market: 'KR', symbol: '005930' });
  });
  it('만료·중복·미수집과 옛 판본 부재를 전체 유니버스 후보 없음으로 바꾸지 않는다', () => {
    for (const row of fixture.cases) {
      const parsed = parseCompanyMacroReview(row.surface_document)!.candidate!;
      if (row.name === 'expired') {
        expect(parsed.outcomes.every(o => o.reason === 'SCENARIO_EXPIRED_AT_ANALYSIS_CUTOFF' && o.distance === null)).toBe(true);
      } else if (row.name === 'duplicate') {
        expect(parsed).toMatchObject({ status: 'HELD', reason: 'EXACT_CANDIDATE_AMBIGUOUS', supplied: 2, exact: 2, shown: 0 });
      } else if (row.name === 'missing') {
        expect(parsed).toMatchObject({ status: 'HELD', reason: 'CANDIDATE_SOURCE_NOT_CAPTURED', shown: 0 });
      }
    }
    expect(parseCompanyCandidateReview(undefined, null, null)).toBeNull();
  });
  it('권한·다른 후보·판본·잘못된 분모·UNKNOWN 가격거리의 0 대체를 거절한다', () => {
    const source = fixture.cases.find(c => c.name === 'observed')!.surface_document;
    for (const mutate of [
      (c: any) => { c.trade_weight = 1; },
      (c: any) => { c.strategy_eligibility = 'ELIGIBLE'; },
      (c: any) => { c.analysis_reference.analysis_id = 'new-analysis'; },
      (c: any) => { c.outcomes[0].scenario.candidate_id = 'new-scan:005930'; },
      (c: any) => { c.coverage.shown_outcomes = 0; },
      (c: any) => { c.source_inputs = {}; },
      (c: any) => { c.outcomes[0].price_distance_pct = null; },
    ]) {
      const wire = structuredClone(source);
      mutate(wire.macro_review.candidate_review);
      expect(() => parseCompanyMacroReview(wire)).toThrow();
    }
    const expired = structuredClone(fixture.cases.find(c => c.name === 'expired')!.surface_document);
    expired.macro_review.candidate_review.outcomes[0].price_distance_pct = 0;
    expect(() => parseCompanyMacroReview(expired)).toThrow();
  });
});
