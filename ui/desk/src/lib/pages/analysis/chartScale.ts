/**
 * 작업 차트 세로 범위(가격축) 조작 — TradingView 처럼(정민님 10-21 "오른쪽 가격축을 끌어도 높낮이가 안 바뀐다").
 * - 가격축 끌기 = 세로 늘이기 · 줄이기(자동 범위가 꺼진다), 가격축 두 번 누르기 = 자동으로, 자동이 꺼진 동안 차트 끌기 = 가로 · 세로 이동.
 *   가격 칸의 가격축 끌기 · 두 번 누르기는 화면이 직접 받는다(10-26 — 라이브러리는 손가락 세로 끌기를 페이지 스크롤로 넘겨 폰에서
 *   축 끌기가 되지 않았다). 끌기 → 범위 계산은 여기(`axisDragSpan`), 두 번 누르기 판정도 여기(`tapAfterRelease`).
 * - 같은 보기(같은 종목 · 시간틀)의 실시간 봉 · 겹침 갱신은 사람이 맞춘 범위를 그대로 둔다. 다른 종목 · 시간틀로 바꾸면 자동으로 되돌린다.
 * - 주문 선 잡기는 그림 칸 안에서만 — 가격축 위에서 누른 손은 언제나 축 끌기다(지정가 선이 지금가에 붙어 있어 축 끌기를 가로챘다).
 */

/** 가격 범위(아래 `from` · 위 `to`, 가격 단위). */
export interface PriceSpan {
  from: number;
  to: number;
}

/**
 * 가격축 끌기 한 번 — 누른 순간의 범위(`span`)와 누른 높이(`y0`, 가격 칸 위 끝 기준 px)와 칸 높이(`height`).
 * 끄는 동안 범위는 언제나 이 처음 범위에서 다시 센다(움직임이 쌓여 흔들리지 않게).
 */
export interface AxisDrag {
  span: PriceSpan;
  y0: number;
  height: number;
}

/** 늘이기 · 줄이기 배수의 바닥 — 한 번 끌기로 범위가 1/10 보다 좁아지지 않는다(차트 라이브러리 가격축 끌기와 같은 값). */
export const AXIS_MIN_COEFF = 0.1;

/**
 * 가격축 끌기 시작 — 범위나 칸 높이가 쓸 수 없으면(첫 그리기 전 · 접힌 칸) null(끌기를 시작하지 않는다).
 */
export function beginAxisDrag(span: PriceSpan | null, y0: number, height: number): AxisDrag | null {
  if (!span || !Number.isFinite(span.from) || !Number.isFinite(span.to) || !(span.to > span.from)) return null;
  if (!Number.isFinite(y0) || !Number.isFinite(height) || height <= 1) return null;
  return { span: { from: span.from, to: span.to }, y0, height };
}

/**
 * 가격축을 `y`(같은 기준 px)까지 끌었을 때의 세로 범위 — TradingView · 토스증권처럼 위로 끌면 범위가 좁아져 봉이 길어지고(확대),
 * 아래로 끌면 넓어져 봉이 짧아진다(축소). 늘이고 줄이는 중심 = 누른 순간 보이던 범위의 가운데. 배수는 차트 라이브러리의 가격축 끌기와
 * 같은 식(누른 높이 · 지금 높이를 아래 끝에서 잰 거리에 칸 높이의 20 % 를 더한 비) — 어디를 눌러도 같은 손맛, 바닥 `AXIS_MIN_COEFF`.
 */
export function axisDragSpan(drag: AxisDrag, y: number): PriceSpan {
  const { span, y0, height } = drag;
  if (!Number.isFinite(y)) return { ...span };
  const pad = (height - 1) * 0.2;
  const start = height - y0;
  const now = Math.max(0, height - y);
  const coeff = Math.max(AXIS_MIN_COEFF, (start + pad) / (now + pad));
  if (!Number.isFinite(coeff)) return { ...span };
  const mid = (span.from + span.to) / 2;
  const half = ((span.to - span.from) / 2) * coeff;
  return { from: mid - half, to: mid + half };
}

/** 두 번 누르기(손가락 두 번 톡 · 마우스 두 번 누르기)로 볼 시간 · 거리 — 이 안의 두 '톡'이면 자동 범위로 되돌린다. */
export const DOUBLE_TAP_MS = 350;
export const DOUBLE_TAP_PX = 24;
/** 누른 뒤 이만큼(px) 안 움직이고 뗀 손 = '톡'(끌기 아님). */
export const TAP_SLOP_PX = 8;

/** 한 번의 톡 — 뗀 시각(ms)과 자리(px). */
export interface Tap {
  t: number;
  x: number;
  y: number;
}

/**
 * 손을 뗐을 때 — 이번 손이 톡(`moved` px 가 `TAP_SLOP_PX` 미만)이고 직전 톡(`prev`)과 `DOUBLE_TAP_MS` · `DOUBLE_TAP_PX` 안이면 두 번 누르기.
 * `next` = 다음 비교에 쓸 톡(두 번 누르기를 이뤘거나 끌기였으면 null — 세 번째 톡이 또 되돌리지 않게).
 */
export function tapAfterRelease(prev: Tap | null, now: Tap, moved: number): { double: boolean; next: Tap | null } {
  if (!(moved < TAP_SLOP_PX)) return { double: false, next: null };
  const double =
    prev !== null &&
    now.t - prev.t >= 0 &&
    now.t - prev.t <= DOUBLE_TAP_MS &&
    Math.abs(now.x - prev.x) <= DOUBLE_TAP_PX &&
    Math.abs(now.y - prev.y) <= DOUBLE_TAP_PX;
  return double ? { double: true, next: null } : { double: false, next: now };
}

/** 데이터가 바뀔 때 세로 범위를 어떻게 할지. */
export type ScaleIntent =
  /** 같은 보기 — 사람이 맞춘 범위(자동이면 자동)를 그대로. */
  | 'keep'
  /** 같은 종목의 다른 보기(시간틀 등) — 자동으로 되돌리고, 옛 범위에서 새 자동 범위로 옮긴다. */
  | 'ease'
  /** 다른 종목 · 첫 그리기 — 자동으로 되돌린다(옮김 없음). */
  | 'reset';

/** `resetKey` = market/symbol/tf/… — 앞 두 마디가 종목. */
export function instrumentOf(key: string | null): string | null {
  return key === null ? null : key.split('/').slice(0, 2).join('/');
}

/**
 * 직전에 그린 보기(`heldKey`, 봉 `drawn` 개)와 이번 보기(`resetKey`)로 세로 범위 처리를 고른다.
 * `resetKey` 가 없으면(미니 차트 등) 같은 보기로 보지 않는다.
 */
export function scaleIntent(heldKey: string | null, resetKey: string | null, drawn: number): ScaleIntent {
  if (resetKey !== null && heldKey === resetKey) return 'keep';
  const from = instrumentOf(heldKey);
  if (drawn > 0 && from !== null && from === instrumentOf(resetKey)) return 'ease';
  return 'reset';
}

/**
 * 누른 자리(x, y — 차트 상자 기준 px)에서 잡을 주문 선. 그림 칸(가로 0..`plotRight`, 세로 0..`plotBottom`) 밖이면 없음 —
 * 가격축 · 시간축 · 아래 칸 위의 손은 차트 조작이다. 선 y 가 `grab` px 안이면 가장 가까운 선.
 */
export function orderLineAt(
  lines: readonly { key: string; y: number | null }[],
  x: number,
  y: number,
  plotRight: number,
  plotBottom: number,
  grab: number,
): string | null {
  if (!(x >= 0 && x < plotRight && y >= 0 && y < plotBottom)) return null;
  let best: string | null = null;
  let gap = grab + 1;
  for (const l of lines) {
    if (l.y === null) continue;
    const d = Math.abs(l.y - y);
    if (d < gap) {
      gap = d;
      best = l.key;
    }
  }
  return best;
}
