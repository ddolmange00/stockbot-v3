/**
 * 관계망(plan/UI.md §21.1 · §21.2) 공용 표현 — 순수 함수만.
 *
 * - **색 = 서버 값의 표현**: 상대강도 차(%p) 부호·크기 3단(범례에 기준). 값이 없으면 `none`(회색) — 0 으로 칠하지 않는다.
 * - 그래프 배치·선택은 `constellation.ts`(§21.2 캔버스).
 */

export type Tone = 'up3' | 'up2' | 'up1' | 'down1' | 'down2' | 'down3' | 'none';

/** 범례 기준(%p) — 화면 표현 규칙이지 판정이 아니다. */
export const TONE_CUTS = [1, 5] as const;

export const TONE_LEGEND: { tone: Tone; label: string }[] = [
  { tone: 'up3', label: '+5%p 이상' },
  { tone: 'up2', label: '+1 ~ +5%p' },
  { tone: 'up1', label: '0 ~ +1%p' },
  { tone: 'down1', label: '−1 ~ 0%p' },
  { tone: 'down2', label: '−5 ~ −1%p' },
  { tone: 'down3', label: '−5%p 이하' },
  { tone: 'none', label: '값 없음' },
];

export function tone(value: number | null): Tone {
  if (value === null || !Number.isFinite(value)) return 'none';
  const a = Math.abs(value);
  const step = a >= TONE_CUTS[1] ? 3 : a >= TONE_CUTS[0] ? 2 : 1;
  return `${value >= 0 ? 'up' : 'down'}${step}` as Tone;
}

/** `+1.234%` · `−0.5%p` — 값이 없으면 null(호출자가 사유를 적는다). */
export function pctText(value: number | null, unit: '%' | '%p' = '%'): string | null {
  if (value === null || !Number.isFinite(value)) return null;
  // 반올림하면 0 인 값은 부호 없이 0(−0 으로 보이지 않게).
  if (Math.abs(value) < 0.005) return `0${unit}`;
  const sign = value > 0 ? '+' : value < 0 ? '−' : '';
  return `${sign}${Math.abs(value).toLocaleString('ko-KR', { maximumFractionDigits: 2 })}${unit}`;
}

export function rsAt<T extends { window: number }>(rows: readonly T[], window: number): T | null {
  return rows.find((r) => r.window === window) ?? null;
}
