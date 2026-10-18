/**
 * 주문 창의 가격 눈금(정민님 10-19 확정 시안) — 한 줄 위에 이름 붙은 표지(손절선 · 본절 · 무효 · 평단 · 지금 · 익절선 또는 매수 차수,
 * 매도1 · 매수1 은 작은 표지). 이름표는 위 · 아래 두 줄씩 — 같은 쪽의 앞 이름표와 겹치면 둘째 줄, 둘 다 겹치면 첫 줄(시안의 규칙).
 * 가격은 서버 값과 사람이 친 줄 그대로 — 여기는 x 위치와 이름표 줄만 정한다.
 */

export type MarkTone = 'stop' | 'breakeven' | 'inval' | 'avg' | 'now' | 'tp' | 'leg' | 'quote';

export interface Mark {
  key: string;
  price: number;
  label: string;
  tone: MarkTone;
  side: 'up' | 'down';
  small?: boolean;
}

export interface Placed extends Mark {
  x: number;
  /** 0 = 선에 가까운 줄, 1 = 바깥 줄. */
  row: 0 | 1;
  /** 이름표 글자(이름 + 가격). */
  text: string;
}

/** 이름표 폭 추정(px, 9.5px 글꼴) — 한글은 넓게. */
export function labelWidth(text: string): number {
  let w = 0;
  for (const ch of text) w += /[ㄱ-힝]/.test(ch) ? 9.5 : 5.8;
  return w;
}

/**
 * 표지를 놓는다 — `width` 안에 `pad` 를 두고 가격 비례로 x, 낮은 가격부터 같은 쪽 이름표가 겹치지 않게 줄을 고른다. `extra` = 표지는
 * 없어도 범위에 넣을 가격(지금 · 평단).
 */
export function placeMarks(marks: readonly Mark[], extra: readonly number[], width: number, pad = 16, fmt: (p: number) => string = String): Placed[] {
  const prices = [...marks.map((m) => m.price), ...extra].filter((p) => Number.isFinite(p));
  if (!prices.length) return [];
  const lo = Math.min(...prices);
  const hi = Math.max(...prices);
  const span = Math.max(hi - lo, Number.EPSILON);
  const x = (p: number) => (hi === lo ? width / 2 : pad + ((p - lo) / span) * (width - 2 * pad));
  const end = { up: [-Infinity, -Infinity], down: [-Infinity, -Infinity] };
  return [...marks]
    .sort((a, b) => a.price - b.price)
    .map((m) => {
      const text = `${m.label} ${fmt(m.price)}`;
      const w = labelWidth(text);
      const cx = x(m.price);
      const from = cx - w / 2 - 2;
      const rows = end[m.side];
      const row: 0 | 1 = rows[0] < from ? 0 : rows[1] < from ? 1 : 0;
      rows[row] = cx + w / 2;
      return { ...m, x: cx, row, text };
    });
}

/** 범위 안 가격의 x(지금 · 평단 표지용) — `placeMarks` 와 같은 눈금. */
export function scaleOf(marks: readonly Mark[], extra: readonly number[], width: number, pad = 16): ((p: number) => number) | null {
  const prices = [...marks.map((m) => m.price), ...extra].filter((p) => Number.isFinite(p));
  if (!prices.length) return null;
  const lo = Math.min(...prices);
  const hi = Math.max(...prices);
  if (hi === lo) return () => width / 2;
  return (p: number) => pad + ((p - lo) / (hi - lo)) * (width - 2 * pad);
}
