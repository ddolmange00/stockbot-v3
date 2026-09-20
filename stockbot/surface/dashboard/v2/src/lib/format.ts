/** 표시 포맷 — 없는 값은 "미수집" 으로 명시한다. 0 으로 강등하지 않는다. */

export const MISSING_LABEL = '미수집';

/** mcap 단위는 억원(KRW 100m). null 이면 미수집. */
export function fmtMcap(v: number | null): string {
  if (v === null || v === undefined || !Number.isFinite(v)) return MISSING_LABEL;
  if (Math.abs(v) >= 10000) {
    const jo = v / 10000;
    return `${jo.toLocaleString('ko-KR', { maximumFractionDigits: jo >= 100 ? 0 : 2 })}조원`;
  }
  return `${Math.round(v).toLocaleString('ko-KR')}억원`;
}

/** "20260918" → "2026-09-18". 형식이 다르면 원문 그대로. */
export function fmtAsof(v: string | null): string {
  if (!v) return MISSING_LABEL;
  if (/^\d{8}$/.test(v)) return `${v.slice(0, 4)}-${v.slice(4, 6)}-${v.slice(6, 8)}`;
  return v;
}

export function fmtInt(v: number): string {
  return v.toLocaleString('ko-KR');
}

export function fmtMs(v: number): string {
  return v >= 100 ? `${Math.round(v)}ms` : `${v.toFixed(1)}ms`;
}
