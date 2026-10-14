/** Producer-owned financial research. The desk validates and formats, never calculates TTM. */
import { fail, has, list, num, numOrNull, obj, oneOf, str, strOrNull, time } from './guard';

export const FINANCIAL_FLOW_FIELDS = ['revenue', 'operating_profit', 'net_income', 'operating_cash_flow', 'free_cash_flow', 'interest_paid'] as const;
export type FinancialFlowField = (typeof FINANCIAL_FLOW_FIELDS)[number];
export interface FinancialMetric {
  value: number | null;
  status: 'READY' | 'PROXY_INPUT' | 'NOT_READY';
  reason: string | null;
  method: string | null;
}
export interface FinancialQuarter {
  fiscal_year: number;
  fiscal_quarter: number;
  metrics: Record<FinancialFlowField, FinancialMetric>;
}
export interface FinancialGroup {
  statement_scope: 'CONSOLIDATED' | 'SEPARATE' | 'UNKNOWN';
  currency: string;
  output_unit: number;
  anchor: { fiscal_year: number; fiscal_quarter: number };
  quarters: FinancialQuarter[];
  ttm: Record<FinancialFlowField, FinancialMetric>;
  ratios: Record<'cash_conversion' | 'free_cash_flow_margin_pct' | 'operating_margin_pct', FinancialMetric>;
}
export interface FinancialComparison {
  /** 판단 권한 — 생산자 계약상 늘 연구 전용(검증된 값). 화면의 관측 표지가 읽는다. */
  authority: 'RESEARCH_ONLY_NOT_EXECUTION';
  analysis_id: string;
  evidence_set_id: string;
  pit_cutoff: string;
  status: 'READY' | 'PARTIAL' | 'NOT_READY';
  groups: FinancialGroup[];
  input_receipts: Record<string, unknown>[];
  limits: string[];
}

function fiscal(value: unknown, path: string, quarter: boolean): number {
  const result = num(value, path);
  if (!Number.isInteger(result) || (quarter ? result < 1 || result > 4 : result < 1900)) fail(path, quarter ? '분기 정수 1–4' : '회계연도 정수', value);
  return result;
}

function metric(value: unknown, path: string): FinancialMetric {
  const row = obj(value, path);
  const status = oneOf(has(row, 'status', path), `${path}.status`, ['READY', 'PROXY_INPUT', 'NOT_READY'] as const);
  const amount = numOrNull(has(row, 'value', path), `${path}.value`);
  const reason = strOrNull(has(row, 'reason', path), `${path}.reason`);
  if ((status === 'NOT_READY' && (amount !== null || !reason)) || (status !== 'NOT_READY' && (amount === null || reason !== null))) fail(path, '충족 상태와 금액/부족 사유 일치', value);
  return { value: amount, status, reason, method: 'method' in row ? strOrNull(row.method, `${path}.method`) : null };
}

function metrics(value: unknown, path: string): Record<FinancialFlowField, FinancialMetric> {
  const row = obj(value, path);
  return Object.fromEntries(FINANCIAL_FLOW_FIELDS.map((field) => [field, metric(has(row, field, path), `${path}.${field}`)])) as Record<FinancialFlowField, FinancialMetric>;
}

/**
 * SEC 재무 영수증 규칙 판본 중 이 화면이 읽는 것 — v2 = 같은 길이 기간만, v3 = 52·53주 회계연도의 전년 같은 회계 기간(끝 날짜 7일 이내)도
 * 전년 대비로 잼(8f 855e201ef, G9). 저장된 v2 영수증은 그대로 유효하다(Rust `staging::FLOW_RECEIPT_RULES` 와 같은 목록).
 */
export const SEC_FLOW_RECEIPT_RULES = ['sec-financial-flow.v2.exact_duration', 'sec-financial-flow.v3.fiscal_calendar_yoy'] as const;

export function parseFinancialComparison(value: unknown, path = 'financial_comparison'): FinancialComparison | null {
  if (value === null) return null;
  const root = obj(value, path);
  const rule = oneOf(has(root, 'rule_version', path), `${path}.rule_version`, ['financial-comparison.v1.fiscal_flow_receipts', 'financial-comparison.v2.exact_flow_duration'] as const);
  for (const [key, expected] of Object.entries({ schema: 'financial_comparison.v1', authority: 'RESEARCH_ONLY_NOT_EXECUTION', status_basis: 'TTM_ARITHMETIC_COMPLETENESS_ONLY' })) {
    if (has(root, key, path) !== expected) fail(`${path}.${key}`, expected, root[key]);
  }
  const groups = list(has(root, 'groups', path), `${path}.groups`, (value, groupPath) => {
    const group = obj(value, groupPath);
    const anchor = obj(has(group, 'anchor', groupPath), `${groupPath}.anchor`);
    const quarters = list(has(group, 'quarters', groupPath), `${groupPath}.quarters`, (value, quarterPath) => {
      const row = obj(value, quarterPath);
      return { fiscal_year: fiscal(row.fiscal_year, `${quarterPath}.fiscal_year`, false), fiscal_quarter: fiscal(row.fiscal_quarter, `${quarterPath}.fiscal_quarter`, true), metrics: metrics(row.metrics, `${quarterPath}.metrics`) };
    });
    if (quarters.length !== 4 || group.ttm_input_basis !== 'SAME_NAMED_METRIC_IN_ALL_FOUR_QUARTERS') fail(groupPath, '네 분기 근거 및 동일 계정 TTM 입력 연결', value);
    const end = { fiscal_year: fiscal(anchor.fiscal_year, `${groupPath}.anchor.fiscal_year`, false), fiscal_quarter: fiscal(anchor.fiscal_quarter, `${groupPath}.anchor.fiscal_quarter`, true) };
    const ordinal = end.fiscal_year * 4 + end.fiscal_quarter;
    if (quarters.some((row, i) => row.fiscal_year * 4 + row.fiscal_quarter !== ordinal - 3 + i)) fail(`${groupPath}.quarters`, '기준 분기로 끝나는 네 연속 회계분기', group.quarters);
    const unit = num(group.output_unit, `${groupPath}.output_unit`);
    if (unit !== 1) fail(`${groupPath}.output_unit`, '생산자가 환산한 통화 단위 1', unit);
    const ratios = obj(group.ratios, `${groupPath}.ratios`);
    return {
      statement_scope: oneOf(group.statement_scope, `${groupPath}.statement_scope`, ['CONSOLIDATED', 'SEPARATE', 'UNKNOWN'] as const),
      currency: str(group.currency, `${groupPath}.currency`), output_unit: unit,
      anchor: end,
      quarters, ttm: metrics(group.ttm, `${groupPath}.ttm`),
      ratios: { cash_conversion: metric(ratios.cash_conversion, `${groupPath}.ratios.cash_conversion`), free_cash_flow_margin_pct: metric(ratios.free_cash_flow_margin_pct, `${groupPath}.ratios.free_cash_flow_margin_pct`), operating_margin_pct: metric(ratios.operating_margin_pct, `${groupPath}.ratios.operating_margin_pct`) },
    };
  });
  if (new Set(groups.map((group) => JSON.stringify([group.statement_scope, group.currency]))).size !== groups.length) fail(`${path}.groups`, '중복 없는 회계 범위·통화 묶음', root.groups);
  const inputs = list(root.input_receipts, `${path}.input_receipts`, obj);
  for (const [index, input] of inputs.entries()) {
    const inputPath = `${path}.input_receipts[${index}]`;
    if (!('flow_receipt_source' in input)) {
      if ('flow_periods' in input || 'flow_derivations' in input) fail(inputPath, '원 SEC 입력 참조가 있는 계정별 기간', input);
      continue;
    }
    const source = obj(input.flow_receipt_source, `${inputPath}.flow_receipt_source`);
    const receiptRule = typeof source.rule_version === 'string' ? source.rule_version : null;
    if (rule !== 'financial-comparison.v2.exact_flow_duration' || source.path !== `/financial_periods/${index}/flow_receipt` || receiptRule === null || !(SEC_FLOW_RECEIPT_RULES as readonly string[]).includes(receiptRule) || source.publication_clock !== 'SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY' || typeof source.sha256 !== 'string' || !/^[0-9a-f]{64}$/.test(source.sha256)) fail(inputPath, '지원 판본·원 경로·내용 지문·접수일 한계', source);
    const fields = obj(input.flow_periods, `${inputPath}.flow_periods`);
    const names = [...FINANCIAL_FLOW_FIELDS.filter((field) => field !== 'free_cash_flow'), 'gross_profit', 'capital_expenditure', 'eps'];
    if (Object.keys(fields).length !== names.length) fail(inputPath, '누락 없는 8개 SEC 기간 계정', fields);
    for (const name of names) {
      const fieldPath = `${inputPath}.flow_periods.${name}`;
      const field = obj(has(fields, name, inputPath), fieldPath);
      numOrNull(has(field, 'value', fieldPath), `${fieldPath}.value`);
      str(has(field, 'method', fieldPath), `${fieldPath}.method`);
      strOrNull(has(field, 'reason', fieldPath), `${fieldPath}.reason`);
      if (field.basis !== null) oneOf(field.basis, `${fieldPath}.basis`, ['ANNUAL', 'QUARTER_3M', 'YTD_CUMULATIVE'] as const);
      for (const key of ['start', 'end']) if (field[key] !== null && (typeof field[key] !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(field[key] as string))) fail(`${fieldPath}.${key}`, '원 보고 날짜 또는 null', field[key]);
      if (field.method === 'INPUT_MISSING' && (field.value !== null || field.basis !== null || field.start !== null || field.end !== null || field.reason !== 'INPUT_MISSING')) fail(fieldPath, '원 계정 누락을 정상/0으로 바꾸지 않음', field);
      if (field.method === 'NON_ADDITIVE_EPS' && (name !== 'eps' || field.value !== null || field.reason !== 'EPS_DENOMINATOR_NOT_ADDITIVE')) fail(fieldPath, '누적 EPS의 분기 차분 제외', field);
    }
    const derived = obj(input.flow_derivations, `${inputPath}.flow_derivations`);
    for (const name of ['free_cash_flow', 'interest_coverage', 'gross_margin_pct', 'revenue_yoy_pct', 'operating_profit_yoy_pct', 'net_income_yoy_pct']) {
      const fieldPath = `${inputPath}.flow_derivations.${name}`;
      const field = obj(has(derived, name, inputPath), fieldPath);
      const amount = numOrNull(has(field, 'value', fieldPath), `${fieldPath}.value`);
      const reason = strOrNull(has(field, 'reason', fieldPath), `${fieldPath}.reason`);
      if ((amount === null && !reason) || (amount !== null && reason !== null)) fail(fieldPath, '파생 값과 계산 보류 사유 일치', field);
      str(has(field, 'method', fieldPath), `${fieldPath}.method`);
    }
  }
  return {
    authority: 'RESEARCH_ONLY_NOT_EXECUTION',
    analysis_id: str(root.analysis_id, `${path}.analysis_id`), evidence_set_id: str(root.evidence_set_id, `${path}.evidence_set_id`),
    pit_cutoff: time(root.pit_cutoff, `${path}.pit_cutoff`), status: oneOf(root.status, `${path}.status`, ['READY', 'PARTIAL', 'NOT_READY'] as const),
    groups, input_receipts: inputs, limits: list(root.limits, `${path}.limits`, str),
  };
}
