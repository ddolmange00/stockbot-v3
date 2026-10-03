/** Same-capture backend labor observations; this parser does not infer a regime. */
import { fail, list, num, obj, oneOf, str, strOrNull, time } from './guard';

export interface MacroLaborContext {
  status: 'COMPLETE_LEVELS' | 'PARTIAL' | 'NOT_READY';
  period: string;
  components: {
    metric: string; label: string; survey: string; definitionUrl: string;
    reason: string | null;
    observation: { value: number; unit: string; previous: number | null; previousPeriod: string | null; change: number | null; changeUnit: string; changeReason: string | null } | null;
  }[];
  notes: string[];
  limits: string[];
}

export function parseMacroLaborContext(value: unknown, receiptValue: unknown, period: string, path: string): MacroLaborContext | null {
  if (value === undefined || value === null) return null;
  const root = obj(value, path), receipt = obj(receiptValue, `${path}.actual_receipt`);
  for (const [key, expected] of Object.entries({ schema: 'macro_labor_context.v1', rule_version: 'macro-labor.v1.current_series', authority: 'EXPLANATION_ONLY', trade_weight: 0, regime_status: 'NOT_DETERMINED', company_effect_status: 'NOT_EVALUATED', hash_basis: 'STORED_CAPTURE_RECEIPT' })) {
    if (root[key] !== expected) fail(`${path}.${key}`, String(expected), root[key]);
  }
  if (root.data_period !== period || root.raw_sha256 !== receipt.raw_sha256 || root.captured_at_utc !== receipt.captured_at_utc) fail(path, '동일 실제값의 기간·수집 판본', value);
  time(root.captured_at_utc, `${path}.captured_at_utc`);
  const status = oneOf(root.status, `${path}.status`, ['COMPLETE_LEVELS', 'PARTIAL', 'NOT_READY'] as const);
  const sourceValue = receipt.labor_components;
  const raw = sourceValue !== null && typeof sourceValue === 'object' && !Array.isArray(sourceValue) ? obj(sourceValue, `${path}.source`) : null;
  const inputs = raw && Array.isArray(raw.components) ? raw.components : [];
  const components = list(root.components, `${path}.components`, (value, p) => {
    const row = obj(value, p), definition = obj(row.definition, `${p}.definition`);
    const metric = oneOf(row.metric, `${p}.metric`, ['UNEMPLOYMENT_RATE', 'PARTICIPATION_RATE', 'HOURLY_EARNINGS', 'WEEKLY_HOURS'] as const);
    const state = oneOf(row.status, `${p}.status`, ['OBSERVED_LEVEL', 'NOT_READY'] as const);
    const reason = strOrNull(row.reason, `${p}.reason`);
    const obs = row.observation === null ? null : obj(row.observation, `${p}.observation`);
    if ((state === 'OBSERVED_LEVEL' && (!obs || reason !== null)) || (state === 'NOT_READY' && (obs || !reason))) fail(p, '관측값 또는 미확인 이유', value);
    const observation = obs ? {
      value: num(obs.value, `${p}.observation.value`), unit: str(obs.unit, `${p}.observation.unit`),
      previous: obs.previous_value === null ? null : num(obs.previous_value, `${p}.observation.previous_value`),
      previousPeriod: strOrNull(obs.previous_period, `${p}.observation.previous_period`),
      change: obs.change === null ? null : num(obs.change, `${p}.observation.change`),
      changeUnit: str(obs.change_unit, `${p}.observation.change_unit`),
      changeReason: strOrNull(obs.change_unavailable_reason, `${p}.observation.change_unavailable_reason`),
    } : null;
    if (observation && obs) {
      const matches = inputs.filter((input) => input !== null && typeof input === 'object' && input.metric === metric);
      if (matches.length !== 1) fail(p, '같은 수집의 단일 구성 입력', value);
      const source = obj(matches[0], `${p}.input`), current = obj(source.current, `${p}.input.current`);
      if (raw?.schema !== 'macro_labor_inputs.v1' || raw.data_period !== period || raw.source !== 'BLS_PUBLIC_DATA_API' || raw.basis !== 'CURRENT_OFFICIAL_SERIES' || raw.seasonal_adjustment !== 'SA' || current.value !== observation.value || current.period !== period || obs.data_period !== period || source.series_id !== definition.series_id || source.survey !== definition.survey || source.unit !== observation.unit || definition.unit !== observation.unit || definition.change_unit !== observation.changeUnit || definition.change_calculation !== obs.change_calculation) fail(p, '같은 공식 정의·기간·원입력', value);
      if (observation.previous !== null) {
        const previous = obj(source.previous, `${p}.input.previous`);
        if (previous.value !== observation.previous || previous.period !== observation.previousPeriod) fail(p, '같은 수집의 직전 월 입력', value);
      }
      if ((observation.change === null && !observation.changeReason) || (observation.change !== null && (observation.previous === null || observation.changeReason !== null))) fail(p, '변화값 또는 계산 미확인 이유', value);
    }
    const definitionUrl = str(definition.definition_url, `${p}.definition.definition_url`);
    if (!definitionUrl.startsWith('https://')) fail(p, '공식 정의 https 주소', definitionUrl);
    return { metric, label: str(definition.label, `${p}.definition.label`), survey: str(definition.survey, `${p}.definition.survey`), definitionUrl, reason, observation };
  });
  const observed = components.filter((row) => row.observation !== null).length;
  if (components.length !== 4 || new Set(components.map((row) => row.metric)).size !== 4 || (status === 'COMPLETE_LEVELS' && observed !== 4) || (status === 'PARTIAL' && (observed === 0 || observed === 4)) || (status === 'NOT_READY' && observed !== 0)) fail(path, '고용 구성 관측 범위와 상태', value);
  return { status, period, components, notes: list(root.observation_notes, `${path}.observation_notes`, (value, p) => str(obj(value, p).text, `${p}.text`)), limits: list(root.limits, `${path}.limits`, str) };
}
