/**
 * 실적 추이 묶음 막대의 배치(정민님 10-19 "막대 위 값이 서로 · 기간 이름과 겹치고 잘린다") — 화면 좌표만 계산한다(값은 서버 것 그대로).
 * 이름표는 가로 글자로 자기 막대 위(음수면 아래). 가로로 덮는 이웃 막대보다 위로, 이미 놓인 이웃 이름표와 겹치면 한 줄 더 위로(엇갈림).
 * 맨 위 · 맨 아래 이름표가 막대 영역 밖으로 나가는 만큼을 head · foot 로 돌려준다(잘림 없음).
 */

/** 막대 폭 · 묶음 안 막대 사이 · 막대 영역 높이 · 이름표 줄 높이 · 막대와 이름표 사이(px). */
export const BAR = 28;
export const GAP = 5;
export const PLOT = 150;
export const LINE = 13;
export const PAD = 3;
/** 이름표 글자 폭 추정(11px 고정폭 — 라틴 0.6em, 한글 1em). */
const LATIN = 6.6;
const HANGUL = 11;

export function labelWidth(text: string): number {
  let w = 0;
  for (const ch of text) w += /[ㄱ-힣]/.test(ch) ? HANGUL : LATIN;
  return w;
}

export interface BarBox {
  /** 막대 위 끝 · 높이(막대 영역 좌표, 0 = 맨 위). 값 없음이면 null. */
  top: number | null;
  height: number;
}

export interface LabelBox {
  /** 묶음 왼쪽 기준 가운데 x · 글자 줄 위 끝 y(막대 영역 좌표, 음수 = 영역 위). */
  x: number;
  y: number;
  below: boolean;
}

export interface BarsLayout {
  zero: number;
  bars: BarBox[][];
  labels: LabelBox[][];
  head: number;
  foot: number;
}

const overlapX = (a0: number, a1: number, b0: number, b1: number) => a0 < b1 && b0 < a1;

export function layoutBars(values: readonly (readonly (number | null)[])[], texts: readonly (readonly string[])[]): BarsLayout {
  let pos = 0;
  let neg = 0;
  for (const g of values) for (const v of g) if (v !== null) v >= 0 ? (pos = Math.max(pos, v)) : (neg = Math.max(neg, -v));
  const total = pos + neg || 1;
  const zero = (pos / total) * PLOT;
  const h = (v: number) => Math.max(1, (Math.abs(v) / total) * PLOT);

  let minTop = 0;
  let maxBottom = PLOT;
  const bars: BarBox[][] = [];
  const labels: LabelBox[][] = [];
  for (let gi = 0; gi < values.length; gi++) {
    const g = values[gi];
    const bx = g.map((_, i) => i * (BAR + GAP));
    const box: BarBox[] = g.map((v) => (v === null ? { top: null, height: 0 } : v >= 0 ? { top: zero - h(v), height: h(v) } : { top: zero, height: h(v) }));
    bars.push(box);
    // 위쪽 이름표(양수 · 값 없음) 는 [top, top + LINE], 아래쪽(음수) 도 같은 꼴로 모은다.
    const placed: { x0: number; x1: number; y: number; below: boolean }[] = [];
    const out: LabelBox[] = [];
    for (let i = 0; i < g.length; i++) {
      const v = g[i];
      const below = v !== null && v < 0;
      const w = labelWidth(texts[gi][i]) + 2;
      const cx = bx[i] + BAR / 2;
      const x0 = cx - w / 2;
      const x1 = cx + w / 2;
      let y: number;
      if (!below) {
        let bottom = (v === null ? zero : (box[i].top as number)) - PAD;
        for (let j = 0; j < g.length; j++) {
          const vj = g[j];
          if (j === i || vj === null || vj < 0) continue;
          if (overlapX(x0, x1, bx[j], bx[j] + BAR)) bottom = Math.min(bottom, (box[j].top as number) - PAD);
        }
        y = bottom - LINE;
        for (let moved = true; moved; ) {
          moved = false;
          for (const p of placed) {
            if (p.below || !overlapX(x0, x1, p.x0, p.x1)) continue;
            if (y < p.y + LINE && p.y < y + LINE) {
              y = p.y - LINE;
              moved = true;
            }
          }
        }
        minTop = Math.min(minTop, y);
      } else {
        let top = zero + box[i].height + PAD;
        for (let j = 0; j < g.length; j++) {
          const vj = g[j];
          if (j === i || vj === null || vj >= 0) continue;
          if (overlapX(x0, x1, bx[j], bx[j] + BAR)) top = Math.max(top, zero + box[j].height + PAD);
        }
        y = top;
        for (let moved = true; moved; ) {
          moved = false;
          for (const p of placed) {
            if (!p.below || !overlapX(x0, x1, p.x0, p.x1)) continue;
            if (y < p.y + LINE && p.y < y + LINE) {
              y = p.y + LINE;
              moved = true;
            }
          }
        }
        maxBottom = Math.max(maxBottom, y + LINE);
      }
      placed.push({ x0, x1, y, below });
      out.push({ x: cx, y, below });
    }
    labels.push(out);
  }
  return { zero, bars, labels, head: Math.ceil(-minTop), foot: Math.ceil(maxBottom - PLOT) };
}
