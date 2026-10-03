/** Validate producer evidence; no score, selection or recommendation is produced here. */
export const piotroskiRule = 'piotroski.v2.account_duration';
const names = ['ni_positive', 'cfo_positive', 'roa_increase', 'cfo_gt_ni', 'leverage_decrease', 'current_ratio_increase', 'no_new_issuance', 'gross_margin_increase', 'asset_turnover_increase'];
export interface PiotroskiEvidence {
  components: [string, boolean][];
  missing: Set<string>;
  reasons: Map<string, string>;
  basis: string;
  currentPin: string;
  priorPin: string | null;
}
export function parsePiotroskiEvidence(value: unknown): PiotroskiEvidence | null {
  if (value === null || value === undefined) return null;
  if (typeof value !== 'object' || Array.isArray(value)) throw new Error('재무 품질 근거 형식 오류');
  const raw = value as Record<string, unknown>;
  const text = (v: unknown): v is string => typeof v === 'string' && v.trim().length > 0;
  if (!Array.isArray(raw.components) || !Array.isArray(raw.missing_components) || !text(raw.fundamentals_revision)) throw new Error('재무 품질 원 입력 근거 누락');
  const components: [string, boolean][] = raw.components.map((pair: unknown) => {
    if (!Array.isArray(pair) || pair.length !== 2 || !text(pair[0]) || typeof pair[1] !== 'boolean') throw new Error('재무 품질 항목 값 오류');
    return [pair[0], pair[1]];
  });
  const componentNames = new Set(components.map(([name]) => name));
  const missing = new Set<string>();
  for (const name of raw.missing_components) {
    if (!text(name) || missing.has(name)) throw new Error('재무 품질 제외 항목 오류');
    missing.add(name);
  }
  if (componentNames.size !== components.length) throw new Error('재무 품질 항목 중복');
  if (raw.rule_version == null) {
    if (raw.period_basis != null || raw.prior_fundamentals_revision != null || raw.component_reasons != null) throw new Error('재무 품질 판본 없는 근거');
    return { components, missing, reasons: new Map(), basis: 'LEGACY_UNVERIFIED_ACCOUNT_PERIODS', currentPin: raw.fundamentals_revision, priorPin: null };
  }
  if (raw.rule_version !== piotroskiRule || !text(raw.prior_fundamentals_revision) || !['REPORTED_ACCOUNT_DURATIONS', 'PARTIAL_ACCOUNT_DURATIONS', 'LEGACY_UNVERIFIED_ACCOUNT_PERIODS'].includes(String(raw.period_basis)) || !Array.isArray(raw.component_reasons)) throw new Error('재무 품질 보고기간 검증 판본 오류');
  const reasons = new Map<string, string>();
  for (const pair of raw.component_reasons) {
    if (!Array.isArray(pair) || pair.length !== 2 || !text(pair[0]) || !text(pair[1]) || reasons.has(pair[0])) throw new Error('재무 품질 제외 사유 오류');
    reasons.set(pair[0], pair[1]);
  }
  if (componentNames.size !== 9 || names.some((name) => !componentNames.has(name)) || [...missing].some((name) => !componentNames.has(name) || !reasons.has(name)) || reasons.size !== missing.size || raw.coverage !== 9 - missing.size || !Number.isInteger(raw.f_score) || raw.f_score !== components.filter(([, ok]) => ok).length || components.some(([name, ok]) => missing.has(name) && ok)) throw new Error('재무 품질 점수·관측·제외 근거 불일치');
  return { components, missing, reasons, basis: String(raw.period_basis), currentPin: raw.fundamentals_revision, priorPin: raw.prior_fundamentals_revision };
}
export function piotroskiBasisLabel(basis: string): string {
  return basis === 'REPORTED_ACCOUNT_DURATIONS' ? '계정별 원 보고기간 대조' : basis === 'PARTIAL_ACCOUNT_DURATIONS' ? '한쪽 계정별 보고기간 근거 부족 · 연도 간 비교 보류' : '계정별 원 보고기간이 보존되지 않은 기존 입력';
}
