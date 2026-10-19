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

/** 회계 기간 이름 — 연간 = `FY2026`, 분기 = `FY2027 Q1`(회사 회계연도 그대로 — 달력 달은 `monthsLabel`). */
export function fiscalLabel(year: unknown, quarter: unknown): string {
  const y = typeof year === 'number' && Number.isInteger(year) ? String(year) : '—';
  return typeof quarter === 'number' && Number.isInteger(quarter) ? `FY${y} Q${quarter}` : `FY${y}`;
}

/** 서버가 그 기간 행에 실은 실제 보고 시작 · 끝(SEC 계정 영수증 `flow_receipt.fields.<계정>.start/end`). 없으면 null(국장 DART 행은 싣지 않음). */
export interface PeriodSpan {
  start: string | null;
  end: string;
}
const DATE = /^\d{4}-\d{2}-\d{2}$/;
export function periodSpan(row: FinancialPeriodRow | null | undefined): PeriodSpan | null {
  const receipt = row?.flow_receipt;
  const fields = receipt && typeof receipt === 'object' ? (receipt as FinancialPeriodRow).fields : null;
  if (!fields || typeof fields !== 'object') return null;
  for (const key of ['revenue', 'net_income', 'operating_profit', 'operating_cash_flow']) {
    const f = (fields as FinancialPeriodRow)[key];
    if (!f || typeof f !== 'object') continue;
    const { start, end } = f as FinancialPeriodRow;
    if (typeof end === 'string' && DATE.test(end)) return { start: typeof start === 'string' && DATE.test(start) ? start : null, end };
  }
  return null;
}

/** 하루 뒤(YYYY-MM-DD, UTC 달력 — 시각 없음). */
function nextDay(date: string): string {
  const [y, m, d] = date.split('-').map(Number);
  return new Date(Date.UTC(y, m - 1, d + 1)).toISOString().slice(0, 10);
}

/**
 * 분기 하나의 실제 기간 — 그 분기 행이 있으면 그 행의 영수증, 4분기처럼 행이 없으면(연간 − 앞 세 분기로만 계산) 같은 회계연도 3분기 끝 다음 날 ~
 * 연간 끝(둘 다 서버 영수증의 날짜). 못 정하면 null.
 */
export function quarterSpan(rows: readonly FinancialPeriodRow[], year: number, quarter: number): PeriodSpan | null {
  const own = rows.find((r) => r.period_type === 'QUARTERLY' && r.fiscal_year === year && r.fiscal_quarter === quarter);
  if (own) return periodSpan(own);
  if (quarter !== 4) return null;
  const annual = periodSpan(rows.find((r) => r.period_type === 'ANNUAL' && r.fiscal_year === year));
  if (!annual) return null;
  const q3 = periodSpan(rows.find((r) => r.period_type === 'QUARTERLY' && r.fiscal_year === year && r.fiscal_quarter === 3));
  return { start: q3 ? nextDay(q3.end) : null, end: annual.end };
}

/**
 * 기간이 덮는 달력 달 — `26.02–04`(같은 해) · `25.02–26.01`(해를 넘김). 52·53주 회계연도의 끝이 달 중간이면 그 기간이 대부분 덮는 달로
 * (시작일이 16일 이후면 다음 달부터, 끝이 15일 전이면 앞 달까지). 시작을 모르면 끝 날짜만 `~26.01.25`.
 */
export function monthsLabel(span: PeriodSpan | null): string | null {
  if (!span) return null;
  const [ey, em, ed] = span.end.split('-').map(Number);
  if (!span.start) return `~${String(ey).slice(2)}.${String(em).padStart(2, '0')}.${String(ed).padStart(2, '0')}`;
  const [sy, sm, sd] = span.start.split('-').map(Number);
  let fy = sy;
  let fm = sm;
  if (sd > 15) {
    fm += 1;
    if (fm > 12) {
      fm = 1;
      fy += 1;
    }
  }
  let ty = ey;
  let tm = em;
  if (ed < 15) {
    tm -= 1;
    if (tm < 1) {
      tm = 12;
      ty -= 1;
    }
  }
  const yy = (y: number) => String(y).slice(2);
  const mm = (m: number) => String(m).padStart(2, '0');
  if (fy === ty && fm === tm) return `${yy(fy)}.${mm(fm)}`;
  return fy === ty ? `${yy(fy)}.${mm(fm)}–${mm(tm)}` : `${yy(fy)}.${mm(fm)}–${yy(ty)}.${mm(tm)}`;
}

/** 기간 툴팁의 실제 날짜 — `2026-01-26 ~ 2026-04-26`. */
export function spanText(span: PeriodSpan | null): string | null {
  return span ? `${span.start ?? '시작 미확인'} ~ ${span.end}` : null;
}

/** 서버 빈칸 사유(`<칸>_blank_reason` — 글자 또는 `{text}`) 글자. */
export function blankText(row: FinancialPeriodRow | null | undefined, key: string): string | null {
  const v = row?.[`${key}_blank_reason`];
  if (typeof v === 'string' && v) return v;
  if (v && typeof v === 'object' && typeof (v as FinancialPeriodRow).text === 'string') return (v as FinancialPeriodRow).text as string;
  return null;
}
