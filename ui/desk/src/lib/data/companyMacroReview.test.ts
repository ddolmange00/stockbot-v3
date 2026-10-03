import { describe, expect, it } from 'vitest';
import fixtures from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_macro_research_cases.json';
import { parseCompanyMacroReview } from './companyMacroReview';
import referenceFixture from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_macro_knowledge_retrieval_case.json';
import registrationFixture from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_macro_knowledge_registration_case.json';

const wire = () => structuredClone(fixtures.cases[0].surface_document);
describe('원 연구의 기업 매크로 대조', () => {
  it('실제 등록→연구→Rust fixture의 원문 일치와 미확인을 다른 분모로 읽는다', () => {
    const parsed = parseCompanyMacroReview(registrationFixture.surface_document)!;
    expect(parsed.references?.registration).toMatchObject({ matched: 1, unconfirmed: 3, selectedMatched: 1, selectedUnconfirmed: 2 });
    expect(parsed.references?.registration?.reasons).toHaveLength(3);
    expect(parsed.references?.corpus).toBe(4);
    expect(parsed.references?.selected).toBe(3);
    expect(parseCompanyMacroReview(referenceFixture.surface_document)?.references?.registration).toBeNull();
    const noMacro = { ...registrationFixture.surface_document, status: 'NOT_CAPTURED', blank_reason: '원 macro 입력 없음',
      source_analysis_id: null, source_analysis_revision: null, source_pit_cutoff: null, generated_at_utc: null,
      decision_packet_id: null, research_basis_receipt: null, matches_current_deep_analysis: null, macro_review: null };
    expect(parseCompanyMacroReview(noMacro)?.references?.registration).toEqual(parsed.references?.registration);
    for (const mutate of [
      (r: any) => { r.matched_count = 4; },
      (r: any) => { r.selected_matched_count = 2; r.selected_unconfirmed_count = 1; },
      (r: any) => { r.unconfirmed_reasons = {}; },
      (r: any) => { r.scope = 'STOCK_ELIGIBILITY'; },
      (r: any) => { r.source_capture_as_of_utc = '2099-01-01T00:00:00Z'; },
      (r: any) => { r.latest_events = []; },
    ]) {
      const wire = structuredClone(registrationFixture.surface_document);
      mutate(wire.reference_selection.registration);
      expect(() => parseCompanyMacroReview(wire)).toThrow();
    }
  });
  it('원 참고자료 전체 분모·제외 사유·별도 조회 시점을 실제 Rust 검산 fixture로 읽는다', () => {
    const parsed = parseCompanyMacroReview(referenceFixture.surface_document)!;
    expect(parsed.references?.selected).toBe(1);
    expect(parsed.references?.corpus).toBe(3);
    expect(parsed.references?.asOf).not.toBe(parsed.cutoff);
    expect(parsed.references?.excluded).toEqual([
      { reason: 'REGISTRATION_CLOCK_UNKNOWN', count: 1 },
      { reason: 'REGISTERED_AFTER_REFERENCE_CLOCK', count: 1 },
    ]);
    const noMacro: any = structuredClone(referenceFixture.surface_document);
    Object.assign(noMacro, { status: 'NOT_CAPTURED', blank_reason: '매크로 입력 미캡처', macro_review: null,
      source_analysis_id: null, source_analysis_revision: null, source_pit_cutoff: null,
      generated_at_utc: null, decision_packet_id: null, research_basis_receipt: null, matches_current_deep_analysis: null });
    const independent = parseCompanyMacroReview(noMacro)!;
    expect(independent.review).toBeNull();
    expect(independent.references).toEqual(parsed.references);
    const dated = parseCompanyMacroReview(referenceFixture.new_date_policy_case.surface_document)!;
    expect(dated.references?.datePolicy).toBe('UNZONED_DATE_24H_OFFSET_BOUND.v1');
    expect(dated.references?.selected).toBe(1);
    expect(dated.references?.excluded).toEqual([{ reason: 'PUBLICATION_DATE_DEFINITELY_AFTER_REFERENCE_CLOCK', count: 1 }]);
    for (const mutate of [
      (o: any) => { o.reference_selection.corpus_count = 0; },
      (o: any) => { o.reference_selection.scope = 'STOCK_CANDIDATES'; },
      (o: any) => { o.reference_selection.reference_as_of_utc = '2099-01-01T00:00:00Z'; },
      (o: any) => { o.reference_selection.company_cutoff = o.generated_at_utc; },
      (o: any) => { o.reference_selection.excluded_reasons.SELECTED = 1; },
      (o: any) => { o.knowledge_input_receipt = {}; },
    ]) {
      const wire = structuredClone(referenceFixture.surface_document); mutate(wire);
      expect(() => parseCompanyMacroReview(wire)).toThrow();
    }
  });
  it('실제 Python 생산 및 Rust 지문/원 입력 대조 fixture의 두 대안을 그대로 읽는다', () => {
    for (const fixture of fixtures.cases) {
      const parsed = parseCompanyMacroReview(fixture.surface_document)!;
      expect(parsed.status).toBe('CAPTURED_RESEARCH_INPUT');
      expect(parsed.matchesCurrent).toBe(true);
      expect(parsed.review?.paths.map((path) => path.status)).toEqual(fixture.surface_document.macro_review.conditional_paths.map((path) => path.status));
      expect(parsed.review?.factors[0].axes[0].unit).toBe('PERCENT');
      expect(parsed.review?.factors[0].axes[0].basis).toContain('bp 아님');
      expect(parsed.review?.factors[0].economicValue).toEqual(fixture.surface_document.macro_review.factors[0].economic_reading);
      expect(parsed.review?.candidateStatus).toBe('NOT_EVALUATED_STRATEGY_JOIN_REQUIRED');
    }
  });
  it('미캡처·보류·구 서버 부재를 실제 관측 0이나 정상 조건으로 채우지 않는다', () => {
    expect(parseCompanyMacroReview(undefined)).toBeNull();
    for (const status of ['NOT_CAPTURED', 'NOT_GENERATED', 'NOT_READY']) {
      const parsed = parseCompanyMacroReview({ schema: 'ui.company_macro_review.v1', status, blank_reason: '보류 사유',
        source_analysis_id: null, source_analysis_revision: null, source_pit_cutoff: null, generated_at_utc: null, decision_packet_id: null,
        research_basis_receipt: null, matches_current_deep_analysis: null, macro_review: null })!;
      expect(parsed.review).toBeNull();
      expect(parsed.matchesCurrent).toBeNull();
    }
  });
  it('생산자가 준 UNKNOWN과 실제0을 구분하고 과거 입력 판정을 유지한다', () => {
    const raw: any = wire();
    raw.matches_current_deep_analysis = false;
    raw.macro_review.conditional_paths[0].observed_conditions.inflation_pace_lower = null;
    raw.macro_review.conditional_paths[0].status = 'INSUFFICIENT_INPUTS';
    const factor = raw.macro_review.factors[1];
    factor.economic_reading.observation.value = 0;
    factor.economic_reading.source_receipt.values.actual = 0;
    const parsed = parseCompanyMacroReview(raw)!;
    expect(parsed.matchesCurrent).toBe(false);
    expect(parsed.review?.paths[0].conditions[0].value).toBeNull();
    expect(parsed.review?.paths[0].status).toBe('INSUFFICIENT_INPUTS');
    expect(parsed.review?.factors[1].economic.observation?.value).toBe(0);
  });
  it.each(['authority', 'lineage', 'receipt', 'future_actual', 'future_release', 'unit', 'count', 'condition', 'reaction_clock', 'future_reaction', 'microsecond_future'])('보류해야 하는 %s 계약 오류를 거절한다', (damage) => {
    const raw: any = wire();
    const r = raw.macro_review;
    if (damage === 'authority') r.trade_weight = true;
    if (damage === 'lineage') r.analysis_id = 'another';
    if (damage === 'receipt') raw.research_basis_receipt.macro_input_sha256 = 'a'.repeat(64);
    if (damage === 'future_actual') r.factors[0].economic_reading.source_receipt.captured_at_utc = '2026-08-12T14:00:00Z';
    if (damage === 'future_release') r.factors[0].released_at_utc = '2026-08-12T14:00:00Z';
    if (damage === 'unit') r.factors[0].economic_reading.observation.unit = 'USD';
    if (damage === 'count') r.coverage.input_events += 1;
    if (damage === 'condition') r.conditional_paths[0].observed_conditions.same_month = 0;
    if (damage === 'reaction_clock') r.factors[0].reaction.reaction_validation.as_of = '2026-08-12T14:00:00Z';
    if (damage === 'future_reaction') r.factors[0].reaction.reaction_validation.reaction_captured_at_utc = '2026-08-12T14:00:00Z';
    if (damage === 'microsecond_future') r.factors[0].economic_reading.source_receipt.captured_at_utc = '2026-08-12T13:11:00.000001Z';
    expect(() => parseCompanyMacroReview(raw)).toThrow();
  });
});
