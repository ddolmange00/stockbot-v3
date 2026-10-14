/**
 * 리포트 표 칸의 수 — 근거 `value` + `unit` + `decimals`(8f 9aeeafdfb)를 데스크 규칙으로 그린다. 값은 바꾸지 않고 자릿수와 배율만 정한다.
 * - 금액 칸(`money`)은 한 행 한 배율(그 행의 가장 큰 절댓값 기준 — 조 · 억 · 원 / T · B · M · $): 칸은 수만, 배율은 행 이름 옆에.
 *   같은 행의 기간 열이 1조 2,346억원 · 3,456억원처럼 섞여 읽히지 않게 한다(문장 근거 칩은 리포트 글 그대로 `display`).
 * - 주당 금액 · 비율 · 배수 · 주식 수 · 일수는 칸마다 단위를 붙인다(자릿수 = 코드가 쓴 `decimals`, 없으면 단위 기본).
 * - 값이 없는 옛 문서 · 글 값 · 칸 종류와 단위가 맞지 않는 칸은 null — 화면은 `display` 그대로 그린다.
 */
import type { ReportEvidence } from '../../../data/companyReport';
import type { CellKind } from '../../../data/companyReportLayout';

/** 한 행의 금액 배율 — 칸 값 ÷ `factor`, 소수 `decimals`, 행 이름 옆 `label`. */
export interface MoneyScale {
  factor: number;
  decimals: number;
  label: string;
}

/** 그 행 금액들의 가장 큰 절댓값으로 배율 하나. 금액이 없으면 null. */
export function moneyScale(values: readonly number[], currency: 'KRW' | 'USD'): MoneyScale | null {
  if (values.length === 0) return null;
  const max = Math.max(...values.map((v) => Math.abs(v)));
  if (currency === 'KRW') {
    if (max >= 1e13) return { factor: 1e12, decimals: 1, label: '조 원' };
    if (max >= 1e8) return { factor: 1e8, decimals: 0, label: '억 원' };
    if (max >= 1e4) return { factor: 1e4, decimals: 0, label: '만 원' };
    return { factor: 1, decimals: 0, label: '원' };
  }
  if (max >= 1e12) return { factor: 1e12, decimals: 2, label: '$T' };
  if (max >= 1e9) return { factor: 1e9, decimals: 2, label: '$B' };
  if (max >= 1e6) return { factor: 1e6, decimals: 1, label: '$M' };
  return { factor: 1, decimals: 0, label: '$' };
}

/** 고정 소수 자리 + 천 단위 쉼표, 음수는 화면 빼기표(−). */
export function fixed(value: number, decimals: number): string {
  const body = Math.abs(value).toLocaleString('en-US', { minimumFractionDigits: decimals, maximumFractionDigits: decimals });
  return value < 0 && body.replace(/[0.,]/g, '') !== '' ? `−${body}` : body;
}

const DEFAULT_DECIMALS: Readonly<Record<string, number>> = { pct: 1, pp: 1, bp: 0, multiple: 1, shares: 0, count: 0, days: 0 };
const SUFFIX: Readonly<Record<string, string>> = { pct: '%', pp: '%p', bp: 'bp', multiple: '배', shares: '주', count: '', days: '일' };

/** 이 칸을 행 배율로 그릴 금액인가(칸 종류 `money` · 근거 단위 = 시장 통화 · 수 값). */
export function scaledMoney(e: ReportEvidence, kind: CellKind | null, currency: 'KRW' | 'USD'): e is ReportEvidence & { value: number } {
  return kind === 'money' && e.unit === currency && typeof e.value === 'number';
}

/**
 * 칸 글자 — 행 배율(`scale`, 금액 행만) 또는 칸 단위로. 그릴 수 없으면 null(화면은 `display`).
 */
export function cellNumber(e: ReportEvidence, kind: CellKind | null, currency: 'KRW' | 'USD', scale: MoneyScale | null): string | null {
  if (typeof e.value !== 'number') return null;
  if (scaledMoney(e, kind, currency)) return scale === null ? null : fixed(e.value / scale.factor, scale.decimals);
  if (e.unit === 'KRW' || e.unit === 'USD') {
    // 주당 금액 · 행 배율 밖 금액 — 원은 정수, 달러는 센트(코드가 정한 자리가 있으면 그것).
    if (e.unit !== currency) return null;
    const d = e.decimals ?? (e.unit === 'KRW' ? 0 : 2);
    return e.unit === 'KRW' ? `${fixed(e.value, d)}원` : `${e.value < 0 ? '−' : ''}$${fixed(Math.abs(e.value), d)}`;
  }
  if (!Object.hasOwn(SUFFIX, e.unit)) return null;
  return `${fixed(e.value, e.decimals ?? DEFAULT_DECIMALS[e.unit])}${SUFFIX[e.unit]}`;
}
