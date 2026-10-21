/**
 * 작업 차트 세로 범위(가격축) 조작 — TradingView 처럼(정민님 10-21 "오른쪽 가격축을 끌어도 높낮이가 안 바뀐다").
 * - 가격축 끌기 = 세로 늘이기 · 줄이기(자동 범위가 꺼진다), 가격축 두 번 누르기 = 자동으로, 자동이 꺼진 동안 차트 끌기 = 가로 · 세로 이동.
 *   (조작 자체는 차트 라이브러리 — 여기는 화면이 정하는 두 가지만.)
 * - 같은 보기(같은 종목 · 시간틀)의 실시간 봉 · 겹침 갱신은 사람이 맞춘 범위를 그대로 둔다. 다른 종목 · 시간틀로 바꾸면 자동으로 되돌린다.
 * - 주문 선 잡기는 그림 칸 안에서만 — 가격축 위에서 누른 손은 언제나 축 끌기다(지정가 선이 지금가에 붙어 있어 축 끌기를 가로챘다).
 */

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
