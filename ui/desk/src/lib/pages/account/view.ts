/**
 * 계좌(§5.5 · §20 `ui.account.v1`)의 표시 형식 — 값·판정은 만들지 않는다.
 * 하는 일은 셋뿐이다: 10진 문자열을 통화 최소 단위(원 = 정수 · USD = 소수 둘째 자리)로 반올림해 적기, 분수 비율(0.0486)을
 * 백분율 글자(+4.86%)로 적기, 보기(국장·미장·합산)에 맞는 행 고르기. 원값은 툴팁으로 그대로 보인다.
 */
import { decimalDirection, decimalText } from '../auto/view';
import { NO_REASON, reasonText } from '../../blank';
import { say } from '../../glossary';
import type { LinePoint } from '../../components/lineChart';
import type { AccountData, AccountMarket, CurvePoint, Fill, Holding, MarketCurvePoint, PeriodKey } from '../../data/stage6';

export type AccountView = AccountMarket | 'ALL';

const PLAIN = /^([+-]?)(\d+)(?:\.(\d+))?$/;

/** 10진 문자열을 소수 `places` 자리로 반올림(절반은 위로 — 표시 전용). 지수 표기 등 다른 모양은 null(호출자가 원문을 보인다). */
export function roundDecimal(value: string, places: number): string | null {
  const m = PLAIN.exec(value);
  if (!m) return null;
  const [, sign, whole, fraction = ''] = m;
  const padded = fraction.padEnd(places + 1, '0');
  const kept = padded.slice(0, places);
  const next = padded.charCodeAt(places) - 48;
  let digits = `${whole}${kept}`.replace(/^0+(?=\d)/, '');
  if (next >= 5) {
    // 문자열 자리올림(부동소수 없음).
    const out = digits.split('');
    let i = out.length - 1;
    while (i >= 0) {
      if (out[i] === '9') {
        out[i] = '0';
        i -= 1;
      } else {
        out[i] = String.fromCharCode(out[i].charCodeAt(0) + 1);
        break;
      }
    }
    digits = (i < 0 ? '1' : '') + out.join('');
  }
  const intPart = places ? digits.slice(0, digits.length - places) || '0' : digits;
  const fracPart = places ? digits.slice(digits.length - places).padStart(places, '0') : '';
  const zero = /^0*$/.test(intPart + fracPart);
  return `${sign === '-' && !zero ? '-' : ''}${intPart.replace(/^0+(?=\d)/, '')}${places ? `.${fracPart}` : ''}`;
}

/** 통화의 최소 표시 단위. */
function placesOf(currency: string | null): number {
  return currency === 'KRW' ? 0 : 2;
}

/** 금액 한 칸 — 통화 최소 단위로 반올림한 자릿수 표기 + 단위. 원문이 다른 모양이면 원문 그대로. */
export function amountText(value: string | null, currency: string | null, empty = '—'): string {
  if (value === null) return empty;
  const rounded = roundDecimal(value, placesOf(currency));
  const body = rounded === null ? value : decimalText(rounded);
  const unit = currency === 'KRW' ? '원' : currency ? ` ${currency}` : '';
  return `${body}${unit}`;
}

/** 부호 붙은 금액(손익). */
export function signedAmount(value: string | null, currency: string | null, empty = '—'): string {
  if (value === null) return empty;
  const text = amountText(value, currency, empty);
  const dir = decimalDirection(value);
  return dir === 'up' ? `+${text}` : text;
}

/** 수량·가격 — 반올림 없이 자릿수 구분만(원문이 다른 모양이면 원문). */
export function plainText(value: string | null, empty = '—'): string {
  if (value === null) return empty;
  return PLAIN.test(value) ? decimalText(value) : value;
}

/** 분수 비율(0.0486) → 백분율 글자(+4.86%). 원문이 다른 모양이면 원문 그대로. */
export function fracPct(value: string | null, empty = '—'): string {
  if (value === null) return empty;
  const m = PLAIN.exec(value);
  if (!m) return value;
  const [, sign, whole, fraction = ''] = m;
  // ×100 = 소수점 두 자리 오른쪽으로(문자열 이동).
  const f = fraction.padEnd(2, '0');
  const shifted = `${sign}${whole}${f.slice(0, 2)}${f.length > 2 ? `.${f.slice(2)}` : ''}`;
  const rounded = roundDecimal(shifted, 2) ?? shifted;
  const dir = decimalDirection(value);
  const text = decimalText(rounded.replace(/^-/, ''));
  return `${dir === 'up' ? '+' : dir === 'down' ? '−' : ''}${text}%`;
}

export { decimalDirection };

/** 보기에 맞는 보유 행(국장·미장 = 그 시장 블록, 합산 = 두 시장 + 시장 밖 행). null = 서버가 모른다고 한 상태. */
export function holdingsOf(data: AccountData, view: AccountView): Holding[] | null {
  if (view !== 'ALL') return data.markets[view].holdings;
  const kr = data.markets.KR.holdings;
  const us = data.markets.US.holdings;
  if (kr === null && us === null) return null;
  return [...(kr ?? []), ...(us ?? []), ...data.other_holdings];
}

/** 보기 + 기간에 맞는 체결 — 기간 창(시작·끝 날짜)은 서버가 그 시장 현지 날짜로 준 값을 쓴다. */
export function fillsOf(data: AccountData, view: AccountView, period: PeriodKey | 'all'): Fill[] {
  return data.fills.filter((f) => {
    if (view !== 'ALL' && f.market !== view) return false;
    if (period === 'all') return true;
    if (f.market === null || f.local_date === null) return false;
    const window = data.markets[f.market].realized.periods?.[period];
    if (!window) return false;
    return f.local_date >= window.start && f.local_date <= window.through;
  });
}

export const PERIOD_WORD: Record<PeriodKey | 'all', string> = {
  all: '전체',
  today: '오늘',
  week: '이번 주',
  month: '이번 달',
  year: '올해',
};

export const VIEW_WORD: Record<AccountView, string> = { KR: '국장', US: '미장', ALL: '합산(환산 명시)' };

// ─────────────────────────────── 성장 곡선(표시 좌표만) ───────────────────────────────

/** 곡선 한 날(시장별 · 원화 환산 공통 모양) — 값 · 직전 대비는 서버 10진 문자열. */
export interface CurveDay {
  date: string;
  value: string | null;
  change: string | null;
  basis: string | null;
  blank_reason: string | null;
  /** 원화 환산 곡선만 — 그 날 자본 표본의 판본(서버 `schema_version`), 재계산이면 원래 판본. */
  schema?: string | null;
  restated_from?: string | null;
}

/** 원화 환산 곡선의 점 → 공통 모양. */
export function convertedDays(points: readonly CurvePoint[]): CurveDay[] {
  return points.map((p) => ({
    date: p.date,
    value: p.nav_krw,
    change: p.change,
    basis: 'CAPITAL_SAMPLE',
    blank_reason: p.blank_reason,
    schema: p.schema_version,
    restated_from: p.restated_from,
  }));
}

// ─────────────────────────────── 자본 표본 판본(원화 환산 곡선) ───────────────────────────────

/**
 * 2026-09-28 전 자본 표본의 판본 — 토스 원화 개요의 보유평가(국장 보유만)로 계산해 미장 보유가 빠져 있다(2a capital_snapshot.v2 ·
 * 리드 97 2026-10-11 "행은 두고 화면이 표시"). 서버 `schema_version` 으로만 가른다 — 날짜·값으로 짐작하지 않는다.
 */
export const CAPITAL_V1 = 'capital_snapshot.v1';

export const isCapitalV1 = (schema: string | null | undefined): boolean => schema === CAPITAL_V1;

/** 판본 표지(툴팁 말) — v1 날, v1 에서 다시 계산한 날, v1 바로 뒤 날의 전일 대비. 해당 없으면 null. */
function schemaNote(d: CurveDay, prevSchema: string | null | undefined): string | null {
  if (isCapitalV1(d.schema)) return say('capitalSchema', CAPITAL_V1);
  const parts: string[] = [];
  if (d.restated_from) parts.push(`${isCapitalV1(d.restated_from) ? 'v1' : d.restated_from} 표본을 다시 계산한 값 — ${say('capitalSchema', d.schema, d.schema ?? `판본 값 없음 — ${reasonText(d.blank_reason)}`)}`);
  if (isCapitalV1(prevSchema) && d.change !== null) parts.push(`전일 대비에 판본 변경이 섞임(직전 값은 ${say('capitalSchema', CAPITAL_V1)})`);
  return parts.length ? parts.join(' · ') : null;
}

/**
 * 원화 환산 곡선을 판본으로 나눈 두 선 — v1 날이 없으면 null(한 선 그대로). 점은 그대로 두고 판본으로 거르기만 한다
 * (v1 날은 2026-09-28 전 한 묶음이라 두 선이 겹치지 않는다).
 */
export function splitCapitalV1(days: readonly CurveDay[], points: readonly LinePoint[]): { v1: LinePoint[]; rest: LinePoint[] } | null {
  if (!days.some((d) => isCapitalV1(d.schema))) return null;
  return {
    v1: points.filter((_, i) => isCapitalV1(days[i]?.schema)),
    rest: points.filter((_, i) => !isCapitalV1(days[i]?.schema)),
  };
}

/** v1 날 묶음(값 없는 날 포함) — 날 수 · 처음 · 끝 · v1 에서 다시 계산된 날 수. v1 날이 없으면 null. */
export function capitalV1Summary(days: readonly CurveDay[]): { count: number; first: string; last: string; restated: number } | null {
  const v1 = days.filter((d) => isCapitalV1(d.schema));
  if (!v1.length) return null;
  return { count: v1.length, first: v1[0].date, last: v1[v1.length - 1].date, restated: days.filter((d) => isCapitalV1(d.restated_from)).length };
}

/** 시장별 곡선의 점 → 공통 모양. */
export function marketDays(points: readonly MarketCurvePoint[]): CurveDay[] {
  return points.map((p) => ({ date: p.date, value: p.value, change: p.change, basis: p.basis, blank_reason: p.blank_reason }));
}

/**
 * 차트 좌표 — 10진 문자열을 그리는 위치로만 숫자로 읽는다(글자는 원문 문자열을 amountText 로). 값 없는 날 = null(선이 끊김, 0 아님).
 * `note` = 그 날 값의 출처(사전 말) 또는 값이 없는 사유.
 */
export function chartPoints(days: readonly CurveDay[], basisWord: (code: string) => string): LinePoint[] {
  let prevSchema: string | null | undefined;
  return days.map((d) => {
    let note: string | null;
    if (d.value === null) note = d.blank_reason ?? `값 없음 — ${NO_REASON}`;
    else {
      note = [d.basis ? basisWord(d.basis) : null, schemaNote(d, prevSchema)].filter(Boolean).join(' · ') || null;
      prevSchema = d.schema;
    }
    return {
      x: d.date,
      y: d.value !== null && Number.isFinite(Number(d.value)) ? Number(d.value) : null,
      delta: d.change !== null && Number.isFinite(Number(d.change)) ? Number(d.change) : null,
      note,
    };
  });
}

/** 값 없는 날 — 사유별 날 수(사유 원문 · 처음 나온 순서). 칸 아래 작은 표지 하나의 툴팁에 싣는다. */
export function gapSummary(days: readonly CurveDay[]): { count: number; reasons: string[] } {
  const reasons = new Map<string, number>();
  let count = 0;
  for (const d of days) {
    if (d.value !== null) continue;
    count += 1;
    const r = d.blank_reason ?? NO_REASON;
    reasons.set(r, (reasons.get(r) ?? 0) + 1);
  }
  return { count, reasons: [...reasons].map(([r, n]) => `${n}일 — ${r}`) };
}

/** 값 있는 날의 출처별 날 수(사전 말 · 처음 나온 순서) — "출처" 표지 툴팁. */
export function basisSummary(days: readonly CurveDay[], basisWord: (code: string) => string): string[] {
  const counts = new Map<string, number>();
  for (const d of days) {
    if (d.value === null || !d.basis) continue;
    counts.set(d.basis, (counts.get(d.basis) ?? 0) + 1);
  }
  return [...counts].map(([b, n]) => `${basisWord(b)} ${n}일`);
}
