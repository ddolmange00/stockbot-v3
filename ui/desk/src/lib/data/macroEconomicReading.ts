/** Backend economic observations and conditional paths, without desk judgments. */
import { fail, has, list, num, obj, oneOf, str, strOrNull, time } from './guard';
import { parseMacroLaborContext, type MacroLaborContext } from './macroLaborContext';

export interface MacroEconomicReading {
  status: 'NOT_READY' | 'OBSERVED_FACTOR';
  reason: string | null;
  eventId: string;
  asOf: string | null;
  metricLabel: string | null;
  definitionUrl: string | null;
  observation: { value: number; unit: string; period: string; text: string; previous: number | null; previousPeriod: string | null; priorReason: string | null } | null;
  hypotheses: { title: string; condition: string; opposite: string; marketChecks: string[]; companyChecks: string[] }[];
  capturedAt: string | null;
  receiptHash: string | null;
  limits: string[];
  labor: MacroLaborContext | null;
  laborBlankReason: string | null;
}

export function parseMacroEconomicReading(value: unknown, path = 'economic_reading'): MacroEconomicReading | null {
  if (value === null || value === undefined) return null;
  const root = obj(value, path);
  for (const [key, expected] of Object.entries({ schema: 'macro_economic_reading.v1', rule_version: 'macro-economic.v1.official_current_series', authority: 'EXPLANATION_ONLY', trade_weight: 0 })) {
    if (root[key] !== expected) fail(`${path}.${key}`, String(expected), root[key]);
  }
  const status = oneOf(root.status, `${path}.status`, ['NOT_READY', 'OBSERVED_FACTOR'] as const);
  const reason = strOrNull(has(root, 'reason', path), `${path}.reason`);
  const definition = root.definition === null ? null : obj(root.definition, `${path}.definition`);
  const receipt = root.source_receipt === null ? null : obj(root.source_receipt, `${path}.source_receipt`);
  const row = root.observation === null ? null : obj(root.observation, `${path}.observation`);
  if ((status === 'NOT_READY' && (row !== null || !reason)) || (status === 'OBSERVED_FACTOR' && (!row || !definition || !receipt || reason !== null))) fail(path, '관측 상태와 근거/보류 사유 일치', value);
  const observation = row ? {
    value: num(row.value, `${path}.observation.value`), unit: str(row.unit, `${path}.observation.unit`),
    period: str(row.data_period, `${path}.observation.data_period`), text: str(row.text, `${path}.observation.text`),
    previous: row.previous_current_series === null ? null : num(row.previous_current_series, `${path}.observation.previous_current_series`),
    previousPeriod: strOrNull(row.previous_period, `${path}.observation.previous_period`),
    priorReason: strOrNull(row.previous_unavailable_reason, `${path}.observation.previous_unavailable_reason`),
  } : null;
  if (observation && definition?.unit !== observation.unit) fail(path, '동일 지표 정의와 관측 단위', value);
  if (observation && receipt) {
    const values = obj(receipt.values, `${path}.source_receipt.values`);
    if (values.actual !== observation.value || values.unit !== observation.unit || values.data_period !== observation.period || values.event_id !== root.event_id) fail(path, '같은 수집 영수증의 실제값·단위·기간·일정', value);
    if (observation.previous !== null) {
      if (values.actual_previous_current_series !== observation.previous || values.actual_previous_period !== observation.previousPeriod || observation.previousPeriod === null || observation.priorReason !== null) fail(path, '같은 수집 영수증의 직전 월 비교치·기간', value);
    } else if (observation.previousPeriod !== null || !observation.priorReason) fail(path, '직전 월 결측과 보류 사유 일치', value);
    if (values.actual_series_id !== definition?.series_id || values.actual_calculation !== definition?.calculation || values.actual_source !== 'BLS_PUBLIC_DATA_API' || values.actual_basis !== 'CURRENT_OFFICIAL_SERIES') fail(path, '같은 공식 시계열·계산법·판본 정의', value);
    if (receipt.schema !== 'macro_actual_receipt.v1' || receipt.hash_basis !== 'STORED_CAPTURE_RECEIPT' || typeof receipt.raw_sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(receipt.raw_sha256)) fail(path, '지원하는 실제값 수집 판본·지문', value);
  }
  const hypotheses = list(root.hypotheses, `${path}.hypotheses`, (value, p) => {
    const hypothesis = obj(value, p);
    return { title: str(hypothesis.title, `${p}.title`), condition: str(hypothesis.condition, `${p}.condition`), opposite: str(hypothesis.opposite_case, `${p}.opposite_case`), marketChecks: list(hypothesis.market_checks, `${p}.market_checks`, str), companyChecks: list(hypothesis.company_checks, `${p}.company_checks`, str) };
  });
  if (status === 'NOT_READY' && hypotheses.length) fail(path, '근거 미충족 시 경로 판단 보류', value);
  const definitionUrl = definition ? str(definition.definition_url, `${path}.definition.definition_url`) : null;
  if (definitionUrl !== null && !definitionUrl.startsWith('https://')) fail(`${path}.definition.definition_url`, '공식 정의 https 주소', definitionUrl);
  return {
    status, reason, eventId: str(root.event_id, `${path}.event_id`), asOf: root.pit_cutoff === null ? null : time(root.pit_cutoff, `${path}.pit_cutoff`),
    metricLabel: definition ? str(definition.label, `${path}.definition.label`) : null,
    definitionUrl,
    observation, hypotheses, capturedAt: observation && receipt ? time(receipt.captured_at_utc, `${path}.source_receipt.captured_at_utc`) : null,
    receiptHash: observation && receipt ? str(receipt.raw_sha256, `${path}.source_receipt.raw_sha256`) : null,
    limits: list(root.limits, `${path}.limits`, str),
    labor: observation ? parseMacroLaborContext(root.labor_context, receipt, observation.period, `${path}.labor_context`) : null,
    laborBlankReason: root.labor_context_blank_reason === undefined ? null : strOrNull(root.labor_context_blank_reason, `${path}.labor_context_blank_reason`),
  };
}
