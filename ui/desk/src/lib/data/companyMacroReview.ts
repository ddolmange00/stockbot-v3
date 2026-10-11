/** Stored backend observations and conditional checks; no desk inference or eligibility. */
import { boolOrNull, fail, has, list, num, numOrNull, obj, oneOf, str, strOrNull, time } from './guard';
import { parseMacroEconomicReading, type MacroEconomicReading } from './macroEconomicReading';
import { parseCompanyBusinessComparison, type CompanyBusinessComparison } from './companyBusinessComparison';
import { parseCompanyCandidateReview, type CompanyCandidateReview } from './companyCandidateReview';

export interface CompanyMacroReview {
  status: 'NOT_GENERATED' | 'NOT_CAPTURED' | 'NOT_READY' | 'CAPTURED_RESEARCH_INPUT';
  blankReason: string | null;
  sourceAnalysisId: string | null;
  sourceRevision: string | null;
  cutoff: string | null;
  generatedAt: string | null;
  packetId: string | null;
  matchesCurrent: boolean | null;
  references: {
    asOf: string; corpus: number; selected: number; excluded: { reason: string; count: number }[];
    rankingStatus: string; rankingGroups: number; degradedGroups: number; indexErrorType: string | null; companyCutoff: string; sourceId: string; generatedAt: string; sourceStatus: string; datePolicy: string;
    registration: { asOf: string; matched: number; unconfirmed: number; selectedMatched: number; selectedUnconfirmed: number; reasons: { reason: string; count: number }[] } | null;
  } | null;
  business: CompanyBusinessComparison | null;
  candidate?: CompanyCandidateReview | null;
  review: {
    status: string; reason: string | null; effectStatus: string; candidateStatus: string;
    factors: MacroFactor[];
    paths: ConditionalMacroPath[];
    coverage: { input: number; selected: number; excluded: number; shown: number; omitted: number; reasons: Record<string, number> } | null;
    exclusions: { eventId: string | null; kind: string | null; reason: string; hash: string }[];
    company: { financialStatus: string; businessCount: number; dimensionCount: number; verifiedCount: number; effectStatus: string; strategyStatus: string } | null;
    limits: string[]; inputHash: string; documentHash: string;
  } | null;
}

export interface MacroFactor {
  eventId: string; kind: string; releasedAt: string; validity: string; expiresAt: string | null;
  economic: MacroEconomicReading; economicValue: unknown; counterCase: string;
  reactionStatus: string; reactionLimit: string | null; reactionCapturedAt: string | null;
  axes: { axis: string; basis: string | null; unit: string | null; windows: { minutes: number; value: number | null; status: string; reason: string | null }[] }[];
}
export interface ConditionalMacroPath {
  key: string; title: string; status: string;
  conditions: { key: string; value: boolean | null }[];
  favorable: string; opposite: string; required: string[]; eventIds: string[];
}

const hash = (value: unknown, path: string): string => {
  const s = str(value, path);
  if (!/^[a-f0-9]{64}$/.test(s)) fail(path, 'SHA-256', value);
  return s;
};
const count = (value: unknown, path: string): number => {
  const n = num(value, path);
  if (!Number.isSafeInteger(n) || n < 0) fail(path, '음수 아닌 정수', value);
  return n;
};
const nullableTime = (value: unknown, path: string): string | null => value === null ? null : time(value, path);
// Inputs already passed the UTC time guard. Compare fractional seconds as
// text: Date.parse discards the microseconds retained in backend receipts.
const atOrBefore = (left: string, right: string): boolean => {
  const l = left.slice(0, 19), r = right.slice(0, 19);
  if (l !== r) return l < r;
  const fraction = (s: string) => /\.(\d+)/.exec(s)?.[1] ?? '';
  const lf = fraction(left), rf = fraction(right), width = Math.max(lf.length, rf.length);
  return lf.padEnd(width, '0') <= rf.padEnd(width, '0');
};

/** 생산자 계약의 판단 권한(검증 값 — 다르면 파싱 실패). 화면의 관측 표지가 읽는다. */
export const MACRO_REVIEW_AUTHORITY = 'EXPLANATION_ONLY';

export function parseCompanyMacroReview(value: unknown, path = 'macro_review'): CompanyMacroReview | null {
  if (value === undefined || value === null) return null; // Old server: display absence explicitly.
  const o = obj(value, path);
  if ('knowledge_input_receipt' in o || 'fact_sheet' in o || 'macro_input_receipt' in o) fail(path, '비공개 연구 원문 없는 공개 조회', value);
  if (o.schema !== 'ui.company_macro_review.v1') fail(`${path}.schema`, 'ui.company_macro_review.v1', o.schema);
  const status = oneOf(o.status, `${path}.status`, ['NOT_GENERATED', 'NOT_CAPTURED', 'NOT_READY', 'CAPTURED_RESEARCH_INPUT'] as const);
  const captured = status === 'CAPTURED_RESEARCH_INPUT';
  const blankReason = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  const matchesCurrent = boolOrNull(has(o, 'matches_current_deep_analysis', path), `${path}.matches_current_deep_analysis`);
  const sourceAnalysisId = strOrNull(has(o, 'source_analysis_id', path), `${path}.source_analysis_id`);
  const sourceRevision = strOrNull(has(o, 'source_analysis_revision', path), `${path}.source_analysis_revision`);
  const cutoff = nullableTime(has(o, 'source_pit_cutoff', path), `${path}.source_pit_cutoff`);
  const generatedAt = nullableTime(has(o, 'generated_at_utc', path), `${path}.generated_at_utc`);
  const packetId = strOrNull(has(o, 'decision_packet_id', path), `${path}.decision_packet_id`);
  const reviewValue = has(o, 'macro_review', path);
  let references: CompanyMacroReview['references'] = null;
  if (o.reference_selection != null) {
    const p = `${path}.reference_selection`, ref = obj(o.reference_selection, p);
    if (ref.schema !== 'ui.company_reference_selection.v1' || ref.scope !== 'CURRENT_EXPLANATORY_REFERENCES_NOT_STOCK_CANDIDATES'
        || ref.temporal_evidence !== 'DECLARED_REGISTRATION_AND_PUBLICATION_DATE_NOT_HISTORICAL_AVAILABILITY'
        || (cutoff !== null && ref.company_cutoff !== cutoff)
        || (sourceAnalysisId !== null && ref.source_analysis_id !== sourceAnalysisId)
        || (generatedAt !== null && ref.research_generated_at_utc !== generatedAt)) fail(p, '현재 설명 참고와 회사 분석 시점을 구분한 출처', ref);
    const asOf = time(ref.reference_as_of_utc, `${p}.reference_as_of_utc`);
    const companyCutoff = time(ref.company_cutoff, `${p}.company_cutoff`), refGeneratedAt = time(ref.research_generated_at_utc, `${p}.research_generated_at_utc`);
    if (!atOrBefore(asOf, refGeneratedAt) || !atOrBefore(companyCutoff, refGeneratedAt)) fail(p, '연구 생성 뒤의 자료 조회 금지', ref);
    const corpus = count(ref.corpus_count, `${p}.corpus_count`), selected = count(ref.selected_count, `${p}.selected_count`);
    const excluded = Object.entries(obj(ref.excluded_reasons, `${p}.excluded_reasons`)).map(([reason, n]) => ({
      reason: oneOf(reason, `${p}.excluded_reasons`, ['KIND_FILTER', 'METADATA_FILTER', 'REGISTRATION_CLOCK_UNKNOWN',
        'REGISTERED_AFTER_REFERENCE_CLOCK', 'PUBLICATION_DATE_UNKNOWN', 'PUBLICATION_DATE_AFTER_REFERENCE_DAY',
        'PUBLICATION_DATE_DEFINITELY_AFTER_REFERENCE_CLOCK', 'INJECTION_REJECTED', 'STRATEGY_NOTE_CAP', 'TOP_N_LIMIT', 'CHAR_BUDGET'] as const),
      count: count(n, `${p}.excluded_reasons.${reason}`),
    }));
    if (selected + excluded.reduce((sum, row) => sum + row.count, 0) !== corpus) fail(p, '전체 참고자료 분모와 선택·제외의 일치', ref);
    const sourceStatus = oneOf(ref.source_status, `${p}.source_status`, ['READABLE_ITEMS', 'NO_CANONICAL_ITEMS_NOT_A_HEALTH_RECEIPT'] as const);
    if ((corpus > 0) !== (sourceStatus === 'READABLE_ITEMS')) fail(p, '원 자료 수와 원천 상태의 일치', ref);
    const rankingStatus = oneOf(ref.ranking_status, `${p}.ranking_status`, ['RECENCY', 'RANKED', 'RECENCY_AFTER_ERROR'] as const);
    const rankingGroups = count(ref.ranking_group_count, `${p}.ranking_group_count`), degradedGroups = count(ref.degraded_group_count, `${p}.degraded_group_count`);
    if (degradedGroups > rankingGroups || (rankingStatus === 'RECENCY' && rankingGroups !== 0)
        || (rankingStatus !== 'RECENCY' && rankingGroups === 0) || (rankingStatus === 'RECENCY_AFTER_ERROR' && degradedGroups === 0)) fail(p, '검색 묶음과 미충족 근거의 일치', ref);
    let registration: NonNullable<CompanyMacroReview['references']>['registration'] = null;
    if (ref.registration != null) {
      const q = `${p}.registration`, reg = obj(ref.registration, q);
      if (reg.schema !== 'ui.company_reference_registration.v1'
          || reg.scope !== 'LOCAL_REGISTRATION_CORROBORATION_OF_CAPTURED_NOTES_NOT_STOCK_ELIGIBILITY'
          || reg.temporal_evidence !== 'LOCAL_PUBLISHER_OBSERVATIONS_NOT_UPSTREAM_OR_ARCHIVE_AVAILABILITY'
          || ['items', 'latest_events', 'preparations', 'current_items', 'reference_items', 'document'].some((key) => key in reg)) fail(q, '백엔드 로컬 등록 관측의 공개 분모', reg);
      const registrationAsOf = time(reg.source_capture_as_of_utc, `${q}.source_capture_as_of_utc`);
      const matched = count(reg.matched_count, `${q}.matched_count`), unconfirmed = count(reg.unconfirmed_count, `${q}.unconfirmed_count`);
      const selectedMatched = count(reg.selected_matched_count, `${q}.selected_matched_count`), selectedUnconfirmed = count(reg.selected_unconfirmed_count, `${q}.selected_unconfirmed_count`);
      const reasons = Object.entries(obj(reg.unconfirmed_reasons, `${q}.unconfirmed_reasons`)).map(([reason, n]) => ({
        reason: oneOf(reason, `${q}.unconfirmed_reasons`, ['NO_VISIBLE_OBSERVATION_NOT_A_PAST_ABSENCE_RECEIPT',
          'AMBIGUOUS_LATEST_OBSERVATION_CLOCK', 'LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED', 'CURRENT_BYTES_DIFFER_FROM_LATEST_PUBLICATION'] as const),
        count: count(n, `${q}.unconfirmed_reasons.${reason}`),
      }));
      if (count(reg.corpus_count, `${q}.corpus_count`) !== corpus || count(reg.selected_count, `${q}.selected_count`) !== selected
          || matched + unconfirmed !== corpus || selectedMatched + selectedUnconfirmed !== selected
          || selectedMatched > matched || selectedUnconfirmed > unconfirmed || reasons.some((r) => r.count === 0)
          || reasons.reduce((sum, row) => sum + row.count, 0) !== unconfirmed
          || !atOrBefore(asOf, registrationAsOf) || !atOrBefore(registrationAsOf, refGeneratedAt)) fail(q, '전체·선택 참고자료의 등록 연결 분모/기준시점 일치', reg);
      registration = { asOf: registrationAsOf, matched, unconfirmed, selectedMatched, selectedUnconfirmed, reasons };
    }
    references = { asOf, corpus, selected, excluded, registration, companyCutoff, generatedAt: refGeneratedAt, sourceId: str(ref.source_analysis_id, `${p}.source_analysis_id`), sourceStatus,
      datePolicy: oneOf(ref.publication_date_policy, `${p}.publication_date_policy`, ['UNZONED_DATE_24H_OFFSET_BOUND.v1', 'LEGACY_UTC_REFERENCE_DAY'] as const),
      rankingStatus, rankingGroups, degradedGroups,
      indexErrorType: strOrNull(has(ref, 'index_error_type', p), `${p}.index_error_type`) };
  }
  if (!captured) {
    if (!blankReason || reviewValue !== null || matchesCurrent !== null || o.research_basis_receipt !== null
        || (references !== null && status !== 'NOT_CAPTURED')
        || [sourceAnalysisId, sourceRevision, cutoff, generatedAt, packetId].some((v) => v !== null)) fail(path, '미캡처/보류 사유와 비어 있는 판단', value);
    if (o.business_comparison !== undefined && o.business_comparison !== null) fail(path, '보류 시 사업 비교 없음', o.business_comparison);
    return { status, blankReason, sourceAnalysisId, sourceRevision, cutoff, generatedAt, packetId, matchesCurrent, references, business: null, review: null };
  }
  if (blankReason !== null || !sourceAnalysisId || !sourceRevision || !cutoff || !generatedAt || !packetId || !atOrBefore(cutoff, generatedAt)) fail(path, '당시 연구의 판본·시각·패킷 출처', value);
  const r = obj(reviewValue, `${path}.macro_review`);
  const receipt = obj(o.research_basis_receipt, `${path}.research_basis_receipt`);
  for (const [key, expected] of Object.entries({ schema: 'company_macro_context.v1', rule_version: 'company-macro.v1.pit_conditional_review', authority: MACRO_REVIEW_AUTHORITY, trade_weight: 0, analysis_id: sourceAnalysisId, pit_cutoff: cutoff })) {
    if (r[key] !== expected) fail(`${path}.macro_review.${key}`, String(expected), r[key]);
  }
  if (receipt.schema !== 'company_research_basis.v1' || receipt.source_analysis_id !== sourceAnalysisId || receipt.source_analysis_revision !== sourceRevision || receipt.source_pit_cutoff !== cutoff
      || receipt.evidence_set_id !== r.evidence_set_id || receipt.macro_rule_version !== r.rule_version
      || receipt.analysis_document_sha256 !== r.company_document_sha256 || receipt.macro_input_sha256 !== r.input_sha256) fail(path, '같은 연구 기준 영수증', value);
  const factors = list(r.factors, `${path}.factors`, (value, p): MacroFactor => {
    const factor = obj(value, p);
    const eventId = str(factor.event_id, `${p}.event_id`);
    const releasedAt = time(factor.released_at_utc, `${p}.released_at_utc`);
    const economic = parseMacroEconomicReading(factor.economic_reading, `${p}.economic_reading`);
    if (!economic || economic.status !== 'OBSERVED_FACTOR' || economic.eventId !== eventId || economic.asOf !== cutoff
        || !economic.capturedAt || !atOrBefore(economic.capturedAt, cutoff) || !atOrBefore(releasedAt, cutoff)) fail(p, '기준시점 안의 같은 공식 실제값 수집', value);
    const reaction = obj(factor.reaction, `${p}.reaction`);
    const proof = obj(reaction.reaction_validation, `${p}.reaction.reaction_validation`);
    if (proof.schema !== 'macro_reaction_validation.v1' || proof.as_of !== cutoff) fail(p, '같은 기준시점 반응 검증', proof);
    const reactionCapturedAt = nullableTime(proof.reaction_captured_at_utc, `${p}.reaction.reaction_captured_at_utc`);
    if (reactionCapturedAt !== null && (!atOrBefore(releasedAt, reactionCapturedAt) || !atOrBefore(reactionCapturedAt, cutoff))) fail(p, '발표 뒤·조회 이전 반응 수집', proof);
    const axes = list(proof.axes, `${p}.reaction.axes`, (value, ap) => {
      const axis = obj(value, ap);
      const measurement = axis.measurement === null ? null : obj(axis.measurement, `${ap}.measurement`);
      return { axis: str(axis.axis, `${ap}.axis`), basis: measurement ? strOrNull(measurement.basis, `${ap}.measurement.basis`) : null,
        unit: measurement ? strOrNull(measurement.unit, `${ap}.measurement.unit`) : null,
        windows: list(axis.windows, `${ap}.windows`, (value, wp) => {
          const window = obj(value, wp);
          return { minutes: count(window.minutes, `${wp}.minutes`), value: numOrNull(has(window, 'value', wp), `${wp}.value`),
            status: str(window.status, `${wp}.status`), reason: strOrNull(window.reason_label, `${wp}.reason_label`) };
        }) };
    });
    return { eventId, kind: str(factor.kind, `${p}.kind`), releasedAt,
      validity: str(factor.condition_validity, `${p}.condition_validity`), expiresAt: strOrNull(factor.invalidates_at, `${p}.invalidates_at`),
      economic, economicValue: factor.economic_reading, counterCase: str(reaction.counter_case, `${p}.reaction.counter_case`), axes,
      reactionStatus: str(proof.status_label, `${p}.reaction.status_label`), reactionLimit: strOrNull(proof.verification_limit, `${p}.reaction.verification_limit`),
      reactionCapturedAt };
  });
  const paths = list(r.conditional_paths, `${path}.conditional_paths`, (value, p): ConditionalMacroPath => {
    const row = obj(value, p);
    const conditions = obj(row.observed_conditions, `${p}.observed_conditions`);
    return { key: str(row.key, `${p}.key`), title: str(row.title, `${p}.title`),
      status: oneOf(row.status, `${p}.status`, ['CONTRADICTED_INPUTS', 'PARTIAL_SUPPORT', 'INSUFFICIENT_INPUTS', 'INVALIDATED_OR_UNKNOWN_EXPIRY'] as const),
      conditions: Object.entries(conditions).map(([key, value]) => ({ key, value: boolOrNull(value, `${p}.observed_conditions.${key}`) })),
      favorable: str(row.favorable_if_confirmed, `${p}.favorable_if_confirmed`), opposite: str(row.opposite_case, `${p}.opposite_case`),
      required: list(row.still_required, `${p}.still_required`, str), eventIds: list(row.basis_event_ids, `${p}.basis_event_ids`, str) };
  });
  const c = r.coverage === undefined ? null : obj(r.coverage, `${path}.coverage`);
  const coverage = c ? { input: count(c.input_events, `${path}.coverage.input`), selected: count(c.selected_events, `${path}.coverage.selected`), excluded: count(c.excluded_events, `${path}.coverage.excluded`),
    shown: count(c.excluded_details_shown, `${path}.coverage.shown`), omitted: count(c.excluded_details_omitted, `${path}.coverage.omitted`),
    reasons: Object.fromEntries(Object.entries(obj(c.excluded_reason_counts, `${path}.coverage.reasons`)).map(([key, v]) => [key, count(v, `${path}.coverage.reasons.${key}`)])) } : null;
  if (coverage && (coverage.selected !== factors.length || coverage.selected + coverage.excluded !== coverage.input || coverage.shown + coverage.omitted !== coverage.excluded)) fail(path, '전체 입력·채택·제외 분모 일치', c);
  const company = r.company_inputs === undefined ? null : obj(r.company_inputs, `${path}.company_inputs`);
  return { status, blankReason, sourceAnalysisId, sourceRevision, cutoff, generatedAt, packetId, matchesCurrent, references,
    business: parseCompanyBusinessComparison(o.business_comparison, sourceAnalysisId, cutoff, `${path}.business_comparison`),
    candidate: parseCompanyCandidateReview(r.candidate_review, sourceAnalysisId, cutoff, `${path}.candidate_review`),
    review: { status: str(r.status, `${path}.macro_review.status`), reason: strOrNull(r.reason, `${path}.macro_review.reason`),
      effectStatus: str(r.company_effect_status, `${path}.company_effect_status`), candidateStatus: str(r.candidate_status, `${path}.candidate_status`), factors, paths, coverage,
      exclusions: list(r.excluded_events, `${path}.excluded_events`, (value, p) => { const row = obj(value, p); return {
        eventId: strOrNull(row.event_id, `${p}.event_id`), kind: row.kind === undefined ? null : strOrNull(row.kind, `${p}.kind`), reason: str(row.reason, `${p}.reason`), hash: hash(row.input_sha256, `${p}.input_sha256`) }; }),
      company: company ? { financialStatus: str(company.financial_comparison_status, `${path}.company.financialStatus`), businessCount: count(company.business_fact_count, `${path}.company.businessCount`),
        dimensionCount: count(company.dimension_fact_count, `${path}.company.dimensionCount`), verifiedCount: count(company.verified_quantity_count, `${path}.company.verifiedCount`),
        effectStatus: str(company.exposure_effect_status, `${path}.company.effectStatus`), strategyStatus: str(company.price_and_strategy_status, `${path}.company.strategyStatus`) } : null,
      limits: list(r.limits, `${path}.limits`, str), inputHash: hash(r.input_sha256, `${path}.input_sha256`), documentHash: hash(r.company_document_sha256, `${path}.company_document_sha256`) } };
}
