/** Period selection and labels only: values and judgments remain producer-owned. */
export type FinancialPeriodRow = Record<string, unknown>;
export function periodGroupKey(row: FinancialPeriodRow): string {
  return JSON.stringify([row.statement_scope ?? null, row.currency ?? null, row.unit ?? null]);
}
export function periodGroupLabel(row: FinancialPeriodRow): string {
  const scope = row.statement_scope === 'CONSOLIDATED' ? '연결' : row.statement_scope === 'SEPARATE' ? '별도' : '범위 미확인';
  const currency = typeof row.currency === 'string' ? row.currency : '통화 미확인';
  const unit = typeof row.unit === 'number' && Number.isInteger(row.unit) && row.unit > 0 ? `단위 ${row.unit.toLocaleString()}` : '단위 미확인';
  return `${scope} · ${currency} · ${unit}`;
}
export function fiscalOrder(a: FinancialPeriodRow, b: FinancialPeriodRow): number {
  const year = (row: FinancialPeriodRow) => typeof row.fiscal_year === 'number' && Number.isInteger(row.fiscal_year) ? row.fiscal_year : -1;
  const quarter = (row: FinancialPeriodRow) => typeof row.fiscal_quarter === 'number' && Number.isInteger(row.fiscal_quarter) ? row.fiscal_quarter : -1;
  return year(a) - year(b) || quarter(a) - quarter(b);
}
export function basisLabel(value: unknown): string {
  return value === 'ANNUAL' ? '연간' : value === 'QUARTER_3M' ? '3개월' : value === 'YTD_CUMULATIVE' ? '연초 누적' : '기간 미확인';
}
export function financialReason(reason: string | null): string {
  const labels: Record<string, string> = {
    STATEMENT_SCOPE_UNKNOWN: '연결·별도 범위 미확인', DUPLICATE_FISCAL_PERIOD: '같은 기간의 입력이 중복되어 채택 보류',
    INPUT_FIELD_MISSING: '원 계정 금액 없음', NONFINITE_ARITHMETIC: '계산 가능한 수치 범위 초과',
    COMPATIBLE_PREDECESSOR_YTD_MISSING: '같은 범위의 직전 누적 자료 부족', QUARTER_BASIS_UNVERIFIED: '3개월·누적 기준 미확인',
    DECLARED_ANNUAL_MISSING: '같은 범위의 연간 자료 부족', Q4_QUARTER_INPUTS_MISSING: '4분기를 분리할 앞선 분기 근거 부족',
    FISCAL_QUARTER_MISSING: '해당 회계분기 없음', FOUR_CONSECUTIVE_FISCAL_QUARTERS_REQUIRED: '동일 범위의 네 연속 분기 부족',
    COMPARABLE_TTM_INPUTS_MISSING: '같은 기간의 TTM 분자·분모 부족', NON_POSITIVE_DENOMINATOR: '분모가 0 또는 음수여서 비율 보류',
    INPUT_MISSING: '원 계정 금액 없음', FLOW_DURATION_MISMATCH: '원 계정의 보고 시작·종료 기간 불일치',
    FLOW_BASIS_MISMATCH: '전년 계정의 3개월·누적 기준 불일치', ZERO_DENOMINATOR: '분모가 0이어서 계산 보류',
    PRIOR_YEAR_DURATION_MISMATCH: '전년 보고 경계가 달라 증가율 보류', EPS_DENOMINATOR_NOT_ADDITIVE: '누적 EPS는 주식수 분모가 달라 분기 차분 제외',
    YTD_START_MISMATCH: '누적 보고 시작일 불일치로 분기 차분 보류', YTD_DURATION_MISMATCH: '두 누적의 차이가 3개월 기간에 해당하지 않음',
    INPUT_MISSING_OR_INVALID: '필수 입력 누락 또는 유효 수치 아님',
    CURRENT_NET_INCOME_NOT_ANNUAL: '순이익의 실제 연간 보고기간 근거 부족',
    CURRENT_CFO_OR_PROXY_NOT_ANNUAL: '현금흐름 또는 대리값의 실제 연간 보고기간 근거 부족',
    ROA_NET_INCOME_ANNUAL_PERIOD_MISMATCH: '순이익의 양쪽 연간 보고기간을 대조할 수 없어 ROA 비교 보류',
    CFO_NET_INCOME_ANNUAL_PERIOD_MISMATCH: '현금흐름·순이익의 연간 시작·종료일 불일치 또는 근거 부족',
    GROSS_MARGIN_ANNUAL_PERIOD_MISMATCH: '매출·총이익의 같은 연간 기간 근거 부족',
    REVENUE_ANNUAL_PERIOD_MISMATCH: '양쪽 매출의 연간 보고기간 근거 부족',
  };
  return reason === null ? '' : labels[reason] ?? `계산 보류 · ${reason}`;
}
export function financialMethod(method: string | null): string {
  const labels: Record<string, string> = { DECLARED_QUARTER: '원자료의 3개월 금액', Q1_YTD_IDENTITY: '1분기 누적 = 3개월',
    YTD_DIFFERENCE: '현재 누적 − 직전 분기 누적', ANNUAL_MINUS_Q3_YTD: '연간 − 3분기 누적',
    ANNUAL_MINUS_FIRST_THREE_QUARTERS: '연간 − 앞선 세 분기', FOUR_CONSECUTIVE_FISCAL_QUARTERS: '네 연속 회계분기 합계',
    SAME_FLOW_DURATION_PRIOR_YEAR: '같은 길이의 전년 기간 대비',
    FISCAL_CALENDAR_PRIOR_YEAR: '전년 같은 회계 기간 대비 — 52·53주 회계연도라 끝 날짜가 며칠 다름' };
  return method === null ? '' : labels[method] ?? method;
}
