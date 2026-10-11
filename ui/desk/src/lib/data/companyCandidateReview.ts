/** Read-only original scan conditions. Never computes a score or runtime eligibility. */
import { fail, list, num, numOrNull, obj, oneOf, str, strOrNull, time } from './guard';

export interface CompanyCandidateReview {
  status: 'HELD' | 'RECORDED_SCENARIO_CONDITIONS'; reason: string | null;
  symbol: string; market: string; name: string; analysisId: string; cutoff: string;
  candidateId: string | null; scanRunId: string | null; sourceHash: string;
  price: number | null; priceAsOf: string | null;
  supplied: number; exact: number; shown: number; limits: string[];
  dispositions: { index: number; hash: string; reason: string | null }[];
  outcomes: {
    id: string; playbook: string; status: 'HELD' | 'CONDITIONAL_SETUP_OBSERVED'; reason: string | null;
    entry: number | null; stop: number | null; target: number | null; distance: number | null;
    pit: string; expires: string; evidenceKeys: string[];
    confirmation: Predicate[]; invalidation: Predicate[]; freshness: Predicate[]; timeout: Predicate;
    rejection: string | null;
  }[];
}
interface Predicate { id: string; evaluator: string }
const digest = (value: unknown, path: string) => {
  const s = str(value, path);
  if (!/^[a-f0-9]{64}$/.test(s)) fail(path, 'SHA-256', value);
  return s;
};
const count = (value: unknown, path: string) => {
  const n = num(value, path);
  if (!Number.isSafeInteger(n) || n < 0) fail(path, '음수 아닌 정수', value);
  return n;
};
const predicate = (value: unknown, path: string): Predicate => {
  const o = obj(value, path);
  return { id: str(o.predicate_id, `${path}.predicate_id`), evaluator: str(o.evaluator, `${path}.evaluator`) };
};

/** 생산자 계약의 판단 권한(검증 값 — 다르면 파싱 실패). 화면의 관측 표지가 읽는다. */
export const CANDIDATE_REVIEW_AUTHORITY = 'OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY';

export function parseCompanyCandidateReview(value: unknown, analysisId: string | null, cutoff: string | null,
  path = 'candidate_review'): CompanyCandidateReview | null {
  if (value === undefined) return null; // Legacy absence, not an evaluated empty universe.
  const o = obj(value, path);
  if (o.schema !== 'company_candidate_review.v1' || o.rule_version !== 'company-candidate.v1.exact_source_conditions'
      || o.authority !== CANDIDATE_REVIEW_AUTHORITY || o.trade_weight !== 0 || 'source_inputs' in o
      || o.strategy_eligibility !== 'NOT_EVALUATED_RUNTIME_CAPABILITIES_AND_ACTIVATION_REQUIRED'
      || o.macro_suitability !== 'NOT_EVALUATED_COMPANY_EXPOSURES_REQUIRED') fail(path, '원 후보 관찰 전용 공개 계약', value);
  const subject = obj(o.subject, `${path}.subject`), reference = obj(o.analysis_reference, `${path}.analysis_reference`);
  if (reference.analysis_id !== analysisId || reference.pit_cutoff !== cutoff) fail(path, '같은 원 분석 ID·기준시점', value);
  const sourceHash = digest(o.source_input_sha256, `${path}.source_input_sha256`);
  const input = obj(o.source_input_reference, `${path}.source_input_reference`);
  if (input.source_input_sha256 !== sourceHash || input.source_path !== '/macro_review/candidate_review/source_inputs') fail(path, '보존 원 입력 지문 참조', input);
  const price = obj(o.price_reference, `${path}.price_reference`);
  const coverage = obj(o.coverage, `${path}.coverage`);
  const supplied = count(coverage.supplied_rows, `${path}.coverage.supplied_rows`);
  const exact = count(coverage.exact_rows, `${path}.coverage.exact_rows`);
  const shown = count(coverage.shown_outcomes, `${path}.coverage.shown_outcomes`);
  const status = oneOf(o.status, `${path}.status`, ['HELD', 'RECORDED_SCENARIO_CONDITIONS'] as const);
  const reason = strOrNull(o.reason, `${path}.reason`);
  const outcomes = list(o.outcomes, `${path}.outcomes`, (value, p): CompanyCandidateReview['outcomes'][number] => {
    const row = obj(value, p), scenario = obj(row.scenario, `${p}.scenario`);
    if (row.confirmation_evaluation !== 'NOT_EVALUATED_RUNTIME_OWNED' || row.invalidation_evaluation !== 'NOT_EVALUATED_RUNTIME_OWNED'
        || scenario.candidate_id !== o.candidate_id || scenario.scan_run_id !== o.scan_run_id || scenario.symbol !== subject.symbol
        || row.price_distance_basis !== '(ORIGINAL_SCENARIO_ENTRY / ORIGINAL_ANALYSIS_PRICE - 1) * 100') fail(p, '원 후보 조건·거리 기준·실행 미판정', value);
    digest(row.source_outcome_sha256, `${p}.source_outcome_sha256`);
    const state = oneOf(row.status, `${p}.status`, ['HELD', 'CONDITIONAL_SETUP_OBSERVED'] as const);
    const held = strOrNull(row.reason, `${p}.reason`), distance = numOrNull(row.price_distance_pct, `${p}.price_distance_pct`);
    if ((state === 'HELD' && (held === null || distance !== null)) || (state === 'CONDITIONAL_SETUP_OBSERVED' && (held !== null || distance === null))) fail(p, '보류 사유·가격거리 결측 정합', value);
    return { id: str(scenario.scenario_id, `${p}.id`), playbook: str(scenario.playbook, `${p}.playbook`), status: state, reason: held,
      entry: numOrNull(scenario.entry, `${p}.entry`), stop: numOrNull(scenario.stop, `${p}.stop`), target: numOrNull(scenario.target, `${p}.target`), distance,
      pit: time(scenario.pit_cutoff, `${p}.pit`), expires: time(scenario.valid_until, `${p}.expires`),
      evidenceKeys: list(scenario.evidence_keys, `${p}.evidence_keys`, str),
      confirmation: list(scenario.confirmation, `${p}.confirmation`, predicate), invalidation: list(scenario.invalidation, `${p}.invalidation`, predicate),
      freshness: list(scenario.freshness, `${p}.freshness`, predicate), timeout: predicate(scenario.timeout, `${p}.timeout`),
      rejection: strOrNull(scenario.rejection_reason, `${p}.rejection_reason`) };
  });
  const dispositions = list(o.dispositions, `${path}.dispositions`, (value, p) => {
    const row = obj(value, p);
    return { index: count(row.source_row_index, `${p}.index`), hash: digest(row.source_row_sha256, `${p}.hash`), reason: strOrNull(row.reason, `${p}.reason`) };
  });
  if (exact > supplied || outcomes.length !== shown || dispositions.length > supplied
      || (status === 'HELD' && (reason === null || shown !== 0))
      || (status === 'RECORDED_SCENARIO_CONDITIONS' && (reason !== null || shown === 0 || exact !== 1))) fail(path, '관찰·보류 분모와 사유 정합', value);
  return { status, reason, sourceHash, supplied, exact, shown, dispositions, outcomes,
    symbol: str(subject.symbol, `${path}.symbol`), market: str(subject.market, `${path}.market`), name: str(subject.name, `${path}.name`),
    analysisId: str(reference.analysis_id, `${path}.analysis_id`), cutoff: time(reference.pit_cutoff, `${path}.cutoff`),
    candidateId: strOrNull(o.candidate_id, `${path}.candidate_id`), scanRunId: strOrNull(o.scan_run_id, `${path}.scan_run_id`),
    price: numOrNull(price.value, `${path}.price`), priceAsOf: price.as_of === null ? null : time(price.as_of, `${path}.price_as_of`),
    limits: list(o.limits, `${path}.limits`, str) };
}
