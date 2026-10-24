/**
 * 자동매매 · 포트폴리오(plan/UI.md §5.2, 원천 §18)의 표시 계산 — 배치와 글자만 만든다.
 * 값·판정은 만들지 않는다: 비중(bp)·순서는 서버 값 그대로. 하는 일은 둘 — bp 정수의 % 표기, 서버가 정렬해 보낸 목록의 앞·뒤 자르기.
 */

/** 서버 bp 정수 → "12.34%"(표기만 — 비율을 다시 계산하지 않는다). null = "—". */
export function shareText(bp: number | null): string {
  if (bp === null) return '—';
  const whole = Math.trunc(bp / 100);
  const frac = Math.abs(bp % 100)
    .toString()
    .padStart(2, '0');
  return `${bp < 0 && whole === 0 ? '−' : ''}${whole}.${frac}%`;
}

/**
 * 서버가 실현 손익 큰 순으로 보낸 목록의 앞 n · 뒤 n(겹치지 않게). 행이 2n 보다 적으면 뒤쪽은 앞쪽에 없는 나머지만.
 * 순서·선정 기준은 서버 정렬이다(여기서 다시 정렬하지 않는다).
 */
export function ends<T>(rows: readonly T[], n: number): { top: T[]; bottom: T[] } {
  const top = rows.slice(0, n);
  const rest = rows.slice(top.length);
  const bottom = rest.slice(Math.max(0, rest.length - n)).reverse();
  return { top, bottom };
}
