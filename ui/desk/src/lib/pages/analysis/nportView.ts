/**
 * 펀드 · ETF 보유(N-PORT) 화면의 글자(plan/UI.md §26.0) — 서버 값의 자리만 옮긴다(새 수 · 판정 없음).
 * - 0–1 비율(`Measured<number>`)은 ×100 해 % 로, `*_pct`(이미 퍼센트, `Exact`)는 그대로 % 로 — 두 단위를 섞지 않는다.
 * - 달러는 값 하나마다 배율($T · $B · $M), 주식 수는 정수 + 주.
 * - 없는 값은 '—' 이고 까닭은 사유 사전(nport 소유)의 말 + 서버 설명(툴팁). null 칸의 `<칸>_blank_reason`(서버 문장 — 응답 입구에서
 *   코드는 빠지고 문장만 남는다)도 그 '—' 의 툴팁.
 */
import { fixed, moneyScale } from './report/cellNumber';
import { say } from '../../glossary';
import { kstStamp } from '../../format';
import { conditionView } from '../../reasons.svelte';
import { exactValue, type Exact, type FundStatus, type Measured, type Missing } from '../../data/nport';

/** 달러 한 값 — 그 값에 맞는 배율 하나. */
export function usdText(e: Exact | null | undefined): string {
  const v = exactValue(e);
  if (v === null) return '—';
  const s = moneyScale([v], 'USD');
  if (s === null) return '—';
  const body = fixed(Math.abs(v) / s.factor, s.decimals);
  const unit = s.label === '$' ? '' : s.label.slice(1);
  return `${v < 0 ? '−' : ''}$${body}${unit}`;
}

/** 주식 수(정수) + 주. */
export function sharesText(e: Exact | null | undefined): string {
  const v = exactValue(e);
  return v === null ? '—' : `${fixed(v, 0)}주`;
}

/** 부호 붙은 주식 수 변화(늘면 +). */
export function signedSharesText(e: Exact | null | undefined): string {
  const v = exactValue(e);
  if (v === null) return '—';
  return `${v > 0 ? '+' : v < 0 ? '−' : ''}${fixed(Math.abs(v), 0)}주`;
}

/** 0–1 비율 → %(소수 `digits` 자리). 없으면 '—'. */
export function ratioPctText(m: Measured<number> | null | undefined, digits = 2): string {
  return m && m.value !== null ? `${fixed(m.value * 100, digits)}%` : '—';
}

/** 이미 퍼센트인 정확한 수 → %. */
export function pctText(e: Exact | null | undefined, digits = 2): string {
  const v = exactValue(e);
  return v === null ? '—' : `${fixed(v, digits)}%`;
}

/** 집중도(0–10,000 정수). */
export function hhiText(m: Measured<number>): string {
  return m.value === null ? '—' : fixed(m.value, 0);
}

/** 없는 값의 까닭 — 사전 말(nport 소유, 없으면 그렇다고)과 서버 설명. */
export function missingWhy(m: Pick<Missing, 'missing' | 'detail'> | null | undefined): { text: string; tip: string } | null {
  if (!m) return null;
  const v = conditionView(m.missing, ['nport']);
  return { text: v.known ? v.text : '사유 사전에 없는 빈 원인', tip: [m.detail, `원 코드 ${m.missing}`].join(' · ') };
}

/** 툴팁 글자 — 비지 않은 조각만 ' · ' 로 잇는다(서버의 빈 칸 사유 문장 등), 없으면 null. */
export function tipOf(...parts: (string | null | undefined)[]): string | null {
  const kept = parts.filter((p): p is string => typeof p === 'string' && p.trim() !== '');
  return kept.length ? kept.join(' · ') : null;
}

/** 칸의 없는 까닭(Measured 가 값이면 null). */
export function measuredWhy<T>(m: Measured<T>): { text: string; tip: string } | null {
  return m.missing === null ? null : missingWhy({ missing: m.missing, detail: m.detail });
}

/** 보유 상태 말(직전 보고 대비). */
export function statusWord(s: FundStatus): string {
  return say('fundStatus', s, s);
}

/** 상태의 색 — 늘림 · 새로 = 오름, 줄임 · 빠짐 = 내림, 나머지 무채색. */
export function statusTone(s: FundStatus): 'up' | 'down' | null {
  return s === 'ADDED' || s === 'NEW' ? 'up' : s === 'CUT' || s === 'EXITED' ? 'down' : null;
}

/** 서버 나노초 시각 → 한국 시각 글자. */
export function nsStamp(ns: number, now?: number): string {
  return kstStamp(new Date(Math.floor(ns / 1e6)).toISOString(), now);
}

/** 발행주식수 기준의 말. */
export const SHARES_BASIS_WORD: Readonly<Record<string, string>> = {
  SEC_COMMON_OUTSTANDING: 'SEC 보통주 발행주식수',
  SEC_DILUTED_WAVG: 'SEC 희석 가중평균 주식수',
  COMMON_LISTED: '상장 보통주 수',
  UNDECLARED: '기준을 적지 않은 옛 기록',
};

/** 13F 와 N-PORT 를 더하지 않는 까닭(리드 10-15 — 경고 상자 없이 한 문장). */
export const NPORT_VS_13F = '13F 는 운용사(1억 달러 이상 운용) 단위, N-PORT 는 등록 펀드 · ETF 단위 — 같은 주식이 양쪽에 함께 잡힐 수 있어 두 합계를 더하지 않는다';

/** 국장 — 원천이 들어오기 전 공백(§26.0). */
export const NPORT_KR_GAP = '국장 펀드 보유 — KIS ETF 구성종목 수집 전 · 공모펀드 종목별 보유는 1차 공시 원천 없음';
