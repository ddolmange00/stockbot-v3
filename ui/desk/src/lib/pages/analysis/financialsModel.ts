/**
 * 실적·밸류 절의 재무 배치(정민님 10-19 "같은 숫자가 세 번") — 실적 추이 막대와 재무제표 표가 같은 칸 고르기를 쓴다. 값은 서버 것만:
 * 연간 = 분석 정본 기간 행(`periods`, ANNUAL), 분기 = 생산자가 계산한 3개월 금액(`comparison` — 4분기 포함)이 있으면 그것, 없으면 기간 행의
 * 3개월 기준 값만(누적 값은 3개월로 바꾸지 않는다), TTM = 생산자 TTM(`comparison.ttm` · `ratios`). 화면은 비율·합계를 만들지 않는다.
 */
import type { FinancialComparison, FinancialFlowField, FinancialGroup, FinancialMetric, FinancialQuarter } from '../../data/financialComparison';
import { FINANCIAL_FLOW_FIELDS } from '../../data/financialComparison';
import { basisLabel, blankText, financialMethod, financialReason, fiscalLabel, fiscalOrder, monthsLabel, periodGroupKey, periodSpan, quarterSpan, spanText, type FinancialPeriodRow, type PeriodSpan } from './financialView';
import { moneyText, numberText } from './view';

export type FinView = 'ANNUAL' | 'QUARTER' | 'TTM';
export type CellKind = 'money' | 'pct' | 'x' | 'plain';

/** 표 · 막대의 한 열(기간). */
export interface PeriodCol {
  key: string;
  /** `FY2027 Q1` · `FY2026` · `TTM`. */
  label: string;
  /** 덮는 달력 달(`26.02–04`) — 서버가 날짜를 싣지 않은 기간이면 null. */
  months: string | null;
  /** 실제 날짜(툴팁). */
  span: string | null;
  /** 손익 · 현금 기준(툴팁). */
  basis: string | null;
  row: FinancialPeriodRow | null;
  quarter: FinancialQuarter | null;
  /** 이 열의 금액 통화 · 단위. */
  currency: string | null;
  unit: number | null;
}

/** 한 칸 — 값 또는 빈칸 사유(서버 사유). */
export interface Cell {
  value: number | null;
  reason: string | null;
  /** 계산 방법(생산자 `method`, 툴팁). */
  method: string | null;
}

export interface StatementRow {
  key: string;
  label: string;
  kind: CellKind;
  /** TTM 보기에서 이 행의 원천 — 흐름 계정이면 `ttm`, 생산자 TTM 비율이면 그 비율 이름. 없으면 TTM 에 없음. */
  ttm?: FinancialFlowField | 'operating_margin_pct' | 'free_cash_flow_margin_pct' | 'cash_conversion';
}

/** 재무제표 표의 행(정민님 10-19 목록 순서) — 모든 열이 빈 행은 숨긴다. */
export const STATEMENT_ROWS: readonly StatementRow[] = [
  { key: 'revenue', label: '매출', kind: 'money', ttm: 'revenue' },
  { key: 'operating_profit', label: '영업이익', kind: 'money', ttm: 'operating_profit' },
  { key: 'net_income', label: '순이익', kind: 'money', ttm: 'net_income' },
  { key: 'operating_cash_flow', label: '영업현금흐름', kind: 'money', ttm: 'operating_cash_flow' },
  { key: 'free_cash_flow', label: '잉여현금흐름', kind: 'money', ttm: 'free_cash_flow' },
  { key: 'interest_paid', label: '이자지급(현금)', kind: 'money', ttm: 'interest_paid' },
  { key: 'gross_margin_pct', label: '매출총이익률', kind: 'pct' },
  { key: 'operating_margin_pct', label: '영업이익률', kind: 'pct', ttm: 'operating_margin_pct' },
  { key: 'free_cash_flow_margin_pct', label: 'FCF 마진', kind: 'pct', ttm: 'free_cash_flow_margin_pct' },
  { key: 'cash_conversion', label: '현금전환', kind: 'x', ttm: 'cash_conversion' },
  { key: 'roa_pct', label: 'ROA', kind: 'pct' },
  { key: 'revenue_yoy_pct', label: '매출 증가율', kind: 'pct' },
  { key: 'operating_profit_yoy_pct', label: '영업이익 증가율', kind: 'pct' },
  { key: 'net_income_yoy_pct', label: '순이익 증가율', kind: 'pct' },
  { key: 'debt_ratio_pct', label: '부채비율', kind: 'pct' },
  { key: 'current_ratio_pct', label: '유동비율', kind: 'pct' },
  { key: 'interest_coverage', label: '이자보상(현금지급 기준)', kind: 'x' },
  { key: 'eps', label: 'EPS', kind: 'plain' },
  { key: 'total_assets', label: '자산총계', kind: 'money' },
  { key: 'total_equity', label: '자본총계', kind: 'money' },
  { key: 'cash_and_equivalents', label: '현금성 자산', kind: 'money' },
];

const INCOME: ReadonlySet<string> = new Set(['revenue', 'operating_profit', 'net_income']);
const CASH: ReadonlySet<string> = new Set(['operating_cash_flow', 'free_cash_flow', 'interest_paid']);
const FLOW: ReadonlySet<string> = new Set(FINANCIAL_FLOW_FIELDS);

const num = (row: FinancialPeriodRow | null, key: string): number | null => {
  const v = row?.[key];
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
};
const unitOf = (row: FinancialPeriodRow | null): number | null => (typeof row?.unit === 'number' && Number.isInteger(row.unit) && row.unit > 0 ? row.unit : null);
const currencyOf = (row: FinancialPeriodRow | null): string | null => (typeof row?.currency === 'string' ? row.currency : null);

/** 같은 범위 · 통화 · 단위 묶음의 기간 행. */
export function rowsOf(periods: unknown): FinancialPeriodRow[] {
  return (Array.isArray(periods) ? periods : []).filter((p): p is FinancialPeriodRow => typeof p === 'object' && p !== null && !Array.isArray(p));
}

/** 기간 행 묶음에 맞는 생산자 비교 묶음(범위 · 통화 · 단위가 같은 것). */
export function groupFor(comparison: FinancialComparison | null, rows: readonly FinancialPeriodRow[]): FinancialGroup | null {
  const head = rows[0];
  if (!comparison || !head) return null;
  return comparison.groups.find((g) => periodGroupKey({ statement_scope: g.statement_scope, currency: g.currency, unit: g.output_unit }) === periodGroupKey(head)) ?? null;
}

function basisTip(row: FinancialPeriodRow | null): string | null {
  return row ? `손익 ${basisLabel(row.income_basis)} · 현금 ${basisLabel(row.cash_flow_basis)}` : null;
}

function col(key: string, label: string, span: PeriodSpan | null, row: FinancialPeriodRow | null, quarter: FinancialQuarter | null, group: FinancialGroup | null): PeriodCol {
  return {
    key,
    label,
    months: monthsLabel(span),
    span: spanText(span),
    basis: quarter ? '3개월(생산자 계산)' : basisTip(row),
    row,
    quarter,
    currency: currencyOf(row) ?? group?.currency ?? null,
    unit: unitOf(row) ?? group?.output_unit ?? null,
  };
}

/** 연간 열 — 오래된 것부터. */
export function annualCols(rows: readonly FinancialPeriodRow[]): PeriodCol[] {
  return rows
    .filter((r) => r.period_type === 'ANNUAL')
    .sort(fiscalOrder)
    .map((r) => col(`A${String(r.fiscal_year)}`, fiscalLabel(r.fiscal_year, null), periodSpan(r), r, null, null));
}

/** 분기 열 — 생산자 비교의 분기(4분기 포함)와 기간 행의 분기를 합쳐 오래된 것부터, 최근 `n` 개. */
export function quarterCols(rows: readonly FinancialPeriodRow[], group: FinancialGroup | null, n: number): PeriodCol[] {
  const keys = new Map<string, { y: number; q: number }>();
  for (const r of rows) {
    if (r.period_type !== 'QUARTERLY' || typeof r.fiscal_year !== 'number' || typeof r.fiscal_quarter !== 'number') continue;
    keys.set(`${r.fiscal_year}-${r.fiscal_quarter}`, { y: r.fiscal_year, q: r.fiscal_quarter });
  }
  for (const q of group?.quarters ?? []) keys.set(`${q.fiscal_year}-${q.fiscal_quarter}`, { y: q.fiscal_year, q: q.fiscal_quarter });
  return [...keys.values()]
    .sort((a, b) => a.y - b.y || a.q - b.q)
    .slice(-n)
    .map(({ y, q }) => {
      const row = rows.find((r) => r.period_type === 'QUARTERLY' && r.fiscal_year === y && r.fiscal_quarter === q) ?? null;
      const quarter = group?.quarters.find((x) => x.fiscal_year === y && x.fiscal_quarter === q) ?? null;
      return col(`Q${y}-${q}`, fiscalLabel(y, q), quarterSpan(rows, y, q), row, quarter, group);
    });
}

/** TTM 열 — 생산자 비교 묶음이 있을 때만(네 분기의 첫 시작 ~ 마지막 끝). */
export function ttmCol(rows: readonly FinancialPeriodRow[], group: FinancialGroup | null): PeriodCol | null {
  if (!group) return null;
  const first = group.quarters[0];
  const last = group.quarters.at(-1);
  const a = first ? quarterSpan(rows, first.fiscal_year, first.fiscal_quarter) : null;
  const b = last ? quarterSpan(rows, last.fiscal_year, last.fiscal_quarter) : null;
  const span = b ? { start: a?.start ?? null, end: b.end } : null;
  return { ...col('TTM', 'TTM', span, null, null, group), basis: '네 연속 회계분기 합(생산자 계산)', currency: group.currency, unit: group.output_unit };
}

function fromMetric(m: FinancialMetric | undefined): Cell {
  if (!m) return { value: null, reason: null, method: null };
  const reason = m.status === 'NOT_READY' ? financialReason(m.reason) : m.status === 'PROXY_INPUT' ? '대리 입력 포함' : null;
  return { value: m.value, reason, method: m.method ? financialMethod(m.method) : null };
}

/** 한 칸의 값 — 보기(연간 · 분기 · TTM)와 열에 따라 서버 원천 하나에서만. */
export function cellOf(view: FinView, c: PeriodCol, r: StatementRow, group: FinancialGroup | null): Cell {
  if (view === 'TTM') {
    if (!group || !r.ttm) return { value: null, reason: null, method: null };
    return FLOW.has(r.ttm) ? fromMetric(group.ttm[r.ttm as FinancialFlowField]) : fromMetric(group.ratios[r.ttm as keyof FinancialGroup['ratios']]);
  }
  // 생산자 TTM 비율 행은 TTM 보기에만.
  if (r.ttm && !FLOW.has(r.ttm)) return { value: null, reason: null, method: null };
  if (view === 'QUARTER' && FLOW.has(r.key)) {
    if (c.quarter) return fromMetric(c.quarter.metrics[r.key as FinancialFlowField]);
    const basis = INCOME.has(r.key) ? c.row?.income_basis : CASH.has(r.key) ? c.row?.cash_flow_basis : null;
    if (c.row && basis !== 'QUARTER_3M') return { value: null, reason: `원 값 기준 ${basisLabel(basis)} — 3개월 금액 없음`, method: null };
  }
  if (!c.row) return { value: null, reason: view === 'QUARTER' ? '이 분기 재무 행 없음' : null, method: null };
  const value = num(c.row, r.key);
  return { value, reason: value === null ? blankText(c.row, r.key) : null, method: null };
}

/** 유효 숫자 셋, 소수 끝 0 없이("4.30" → "4.3"). 반올림이 1000 에 닿으면 null(윗 단위로). */
function sig3(x: number): string | null {
  const t = Number(x.toPrecision(3));
  return t >= 1000 ? null : String(t);
}

/** 막대 이름표 금액 — 통화 글자 없이 짧게: USD 유효 숫자 셋 + T · B · M · K("216B" · "81.5B"), KRW 조는 유효 숫자 셋("4.3조"), 억은 정수("1,624억"). */
export function shortMoney(value: number, currency: string | null): string {
  const abs = Math.abs(value);
  const sign = value < 0 ? '−' : '';
  if (currency === 'KRW') {
    if (Math.round(abs / 1e8) >= 10000) return `${sign}${sig3(abs / 1e12) ?? Math.round(abs / 1e12).toLocaleString('ko-KR')}조`;
    if (abs >= 1e8) return `${sign}${Math.round(abs / 1e8).toLocaleString('ko-KR')}억`;
    if (abs >= 1e4) return `${sign}${Math.round(abs / 1e4).toLocaleString('ko-KR')}만`;
    return `${sign}${Math.round(abs).toLocaleString('ko-KR')}`;
  }
  if (currency === 'USD') {
    const units = [[1e12, 'T'], [1e9, 'B'], [1e6, 'M'], [1e3, 'K']] as const;
    for (let i = 0; i < units.length; i++) {
      const [d, u] = units[i];
      if (abs < d) continue;
      const t = sig3(abs / d);
      if (t !== null) return `${sign}${t}${u}`;
      // 반올림이 1000 에 닿음 — 윗 단위 1(T 위는 없음).
      return i === 0 ? `${sign}${Math.round(abs / d).toLocaleString('en-US')}T` : `${sign}1${units[i - 1][1]}`;
    }
    return `${sign}${sig3(abs) ?? Math.round(abs)}`;
  }
  return numberText(value);
}

/** 칸 글자 — 금액은 통화 표기(KRW 억 · 조, USD B · M), 단위가 1 이 아니면 원 숫자 ×단위, 비율 %, 배. `short` = 막대 위 이름표(shortMoney). */
export function cellText(kind: CellKind, value: number | null, currency: string | null, unit: number | null, short = false): string {
  if (value === null) return '—';
  if (kind === 'money') {
    if (unit === null) return `${numberText(value)} · 단위 미확인`;
    if (unit !== 1) return `${numberText(value)} ×${unit}`;
    return short ? shortMoney(value, currency) : moneyText(value, currency);
  }
  if (kind === 'pct') return `${value.toFixed(1)}%`;
  if (kind === 'x') return `${value.toFixed(1)}배`;
  return numberText(value);
}
