/**
 * 공용 선 차트(LineChart.svelte)의 순수 부분 — 축 눈금 · x 합집합 · 가장 가까운 점 · 선 경로(빈 값은 끊김).
 * 값을 만들지 않는다: 그리는 좌표와 눈금 글자만 정한다. 직전 대비(delta)·요약 수치는 호출 쪽이 서버 값으로 넘긴다.
 */

/** 한 점 — `x` 는 정렬 가능한 문자열(거래일 "YYYY-MM-DD" 또는 RFC3339), `y` null = 그 날 값 없음(선이 끊긴다, 0 으로 그리지 않음). */
export interface LinePoint {
  x: string;
  y: number | null;
  /** 직전 점 대비 변화(서버 값) — 있으면 툴팁에 "전일 대비"로 보인다. */
  delta?: number | null;
  /** 이 점에 붙는 짧은 말(값이 없을 때의 사유 · 원천 표지 등) — 툴팁에만. */
  note?: string | null;
}

export type LineTone = 'ink' | 'up' | 'down' | 'muted' | 'accent' | 'warn' | 'gold';

export interface LineSeries {
  id: string;
  /** 툴팁·범례 이름. */
  label: string;
  points: readonly LinePoint[];
  tone?: LineTone;
  /** 이 선의 값 서식(없으면 차트의 yFormat). */
  format?: (v: number) => string;
  /** 이 선의 직전 대비 서식(없으면 format 에 부호). */
  deltaFormat?: (v: number) => string;
}

/** 산점도(ScatterChart.svelte) 한 점 — 좌표는 서버 값을 표시 단위로 나눈 수, 글자는 툴팁용. */
export interface ScatterPoint {
  id: string;
  x: number;
  y: number;
  tone?: LineTone;
  title: string;
  lines?: readonly string[];
}

/** 모든 선의 x 합집합(문자열 순 = 시각 순). */
export function unionX(series: readonly LineSeries[]): string[] {
  const seen = new Set<string>();
  for (const s of series) for (const p of s.points) seen.add(p.x);
  return [...seen].sort();
}

/** 값이 있는 점들의 최소·최대(없으면 null). 유한수만 본다(NaN·Inf 는 값 없음). */
export function extent(series: readonly LineSeries[]): { lo: number; hi: number } | null {
  let lo = Infinity;
  let hi = -Infinity;
  for (const s of series) {
    for (const p of s.points) {
      if (p.y === null || !Number.isFinite(p.y)) continue;
      if (p.y < lo) lo = p.y;
      if (p.y > hi) hi = p.y;
    }
  }
  return lo === Infinity ? null : { lo, hi };
}

/** 사람이 읽는 눈금 간격(1 · 2 · 2.5 · 5 × 10^k). */
function niceStep(span: number, count: number): number {
  const raw = span / Math.max(1, count);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const nice = norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10;
  return nice * mag;
}

/**
 * y 축 범위와 눈금 — 값 범위를 감싸는 눈금(대략 `count` 칸). 값이 하나뿐이면(평평한 선) 그 값 위아래로 반 칸씩 연다.
 * 반환 `lo`·`hi` = 그리는 범위(첫·마지막 눈금).
 */
export function yScale(lo: number, hi: number, count = 4): { lo: number; hi: number; ticks: number[] } {
  if (lo === hi) {
    const pad = lo === 0 ? 1 : Math.abs(lo) * 0.02;
    lo -= pad;
    hi += pad;
  }
  const step = niceStep(hi - lo, count);
  const start = Math.floor(lo / step) * step;
  const end = Math.ceil(hi / step) * step;
  const ticks: number[] = [];
  // 부동소수 누적 오차를 막으려 정수 배로 센다.
  const n = Math.round((end - start) / step);
  for (let i = 0; i <= n; i += 1) ticks.push(Number((start + i * step).toPrecision(12)));
  return { lo: start, hi: end, ticks };
}

/** x 칸 위치(0..n-1)의 픽셀 — 점이 하나면 가운데. */
export function xAt(index: number, count: number, left: number, width: number): number {
  if (count <= 1) return left + width / 2;
  return left + (index / (count - 1)) * width;
}

/** 픽셀 → 가장 가까운 x 칸(범위 밖은 끝 칸). */
export function nearestIndex(px: number, count: number, left: number, width: number): number {
  if (count <= 1) return 0;
  const t = (px - left) / width;
  return Math.min(count - 1, Math.max(0, Math.round(t * (count - 1))));
}

/**
 * 한 선의 경로 — 값이 없는 점에서 끊는다(M 으로 다시 시작). 이어진 점이 하나뿐인 구간은 `dots` 로 돌려 점으로 그린다.
 * `xs` = 합집합 x 순서, `px`·`py` = 좌표 함수.
 */
export function linePath(
  points: readonly LinePoint[],
  xs: readonly string[],
  px: (i: number) => number,
  py: (v: number) => number,
): { d: string; dots: [number, number][] } {
  const byX = new Map(points.map((p) => [p.x, p.y] as const));
  let d = '';
  const dots: [number, number][] = [];
  let run: [number, number][] = [];
  const flush = () => {
    if (run.length === 1) dots.push(run[0]);
    else if (run.length > 1) d += run.map(([x, y], i) => `${i ? 'L' : 'M'}${x.toFixed(1)} ${y.toFixed(1)}`).join(' ') + ' ';
    run = [];
  };
  xs.forEach((x, i) => {
    const y = byX.get(x);
    if (y === undefined) return; // 이 선에 없는 x 는 건너뛴다(다른 선의 날짜) — 끊지 않는다.
    if (y === null || !Number.isFinite(y)) {
      flush();
      return;
    }
    run.push([px(i), py(y)]);
  });
  flush();
  return { d: d.trim(), dots };
}

/** x 축 이름표 위치 — 처음 · 끝 + 폭이 되면 가운데 몇 개(겹치지 않게 `minGap` 픽셀 이상). */
export function xLabelIndexes(count: number, width: number, minGap = 90): number[] {
  if (count === 0) return [];
  if (count === 1) return [0];
  const slots = Math.max(1, Math.min(count - 1, Math.floor(width / minGap)));
  const out = new Set<number>();
  for (let k = 0; k <= slots; k += 1) out.add(Math.round((k / slots) * (count - 1)));
  return [...out].sort((a, b) => a - b);
}
