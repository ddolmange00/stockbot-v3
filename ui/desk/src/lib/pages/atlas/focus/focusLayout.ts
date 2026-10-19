/**
 * 관계 포커스 배치(TERDIEN 시안 AtlasRelation 10-19) — 구역마다 정해진 칸(격자)에 서버 순서대로 놓는다. 그림 좌표일 뿐 값이 아니다.
 * 공급사 왼쪽 · 고객 오른쪽 · 같은 분야 위 · 테마 아래 · 국장↔미장 짝 오른쪽 위 · 같은 발행사·연계 자산 가운데 아래 가까이.
 * 옛 d3-force 배치(10-18)는 테마 12개가 한쪽에 몰리면 원·이름이 겹쳐 읽히지 않았다 — 결정적 격자는 이름표(점 오른쪽 한 줄)가 겹치지 않는다.
 * 좌표 = 무대 가운데(0,0) 기준 px, 무대 반폭 `HALF_W` · 반높이 `HALF_H`.
 */
import type { FocusModel, FocusNode, Zone } from './focusModel';

export interface Placed {
  node: FocusNode;
  x: number;
  y: number;
  r: number;
}

export const HALF_W = 480;
export const HALF_H = 260;

/** 점 반지름 — 시총 제곱근에 비례(관계 종목 안 최대 대비), 시총 없음 = 작은 고정 점. 중심은 가장 크다. */
export function radii(model: FocusModel, rMin = 5, rMax = 11): number[] {
  const all = [model.center, ...model.nodes];
  const caps = all.map((n) => (n.mcap !== null && n.mcap > 0 ? Math.sqrt(n.mcap) : null));
  const max = Math.max(1, ...caps.slice(1).filter((c): c is number => c !== null));
  return caps.map((c, i) => (i === 0 ? rMax + 6 : c === null ? rMin : rMin + ((rMax - rMin) * Math.min(1, c / max))));
}

/** 구역 칸(무대 반폭·반높이 단위) — x0..x1 · y0..y1 안에 최대 cols 열 격자. 점 오른쪽에 이름표가 붙으므로 x1 은 오른쪽 여백을 남긴다. */
const ZONE_BOX: Record<Exclude<Zone, 'center'>, { x0: number; x1: number; y0: number; y1: number; cols: number }> = {
  supplier: { x0: -0.96, x1: -0.66, y0: -0.5, y1: 0.6, cols: 2 },
  customer: { x0: 0.42, x1: 0.72, y0: -0.42, y1: 0.6, cols: 2 },
  peer: { x0: -0.62, x1: 0.22, y0: -0.96, y1: -0.62, cols: 3 },
  cross: { x0: 0.42, x1: 0.78, y0: -0.96, y1: -0.66, cols: 3 },
  theme: { x0: -0.62, x1: 0.22, y0: 0.62, y1: 0.98, cols: 3 },
  near: { x0: -0.34, x1: 0.06, y0: 0.28, y1: 0.46, cols: 3 },
};

/** 같은 입력이면 같은 그림 — 구역 안은 서버 순서(행 먼저). */
export function layoutFocus(model: FocusModel): Placed[] {
  const rs = radii(model);
  const out: Placed[] = [{ node: model.center, x: 0, y: 0, r: rs[0] }];
  const byZone = new Map<Exclude<Zone, 'center'>, number[]>();
  model.nodes.forEach((n, i) => {
    if (n.zone === 'center') return;
    const z = n.zone;
    if (!byZone.has(z)) byZone.set(z, []);
    byZone.get(z)!.push(i);
  });
  for (const [zone, idx] of byZone) {
    const b = ZONE_BOX[zone];
    const cols = Math.max(1, Math.min(b.cols, idx.length));
    const rows = Math.ceil(idx.length / cols);
    idx.forEach((ni, k) => {
      const c = k % cols;
      const r = Math.floor(k / cols);
      const fx = cols === 1 ? 0.5 : c / (cols - 1);
      const fy = rows === 1 ? 0.5 : r / (rows - 1);
      out.push({ node: model.nodes[ni], x: (b.x0 + (b.x1 - b.x0) * fx) * HALF_W, y: (b.y0 + (b.y1 - b.y0) * fy) * HALF_H, r: rs[ni + 1] });
    });
  }
  return out;
}

/** 구역 이름표 자리(무대 반폭·반높이 단위의 왼쪽 위) — 같은 칸 표의 머리. */
export function zoneHead(zone: Exclude<Zone, 'center'>): { x: number; y: number } {
  const b = ZONE_BOX[zone];
  return { x: b.x0 * HALF_W - 6, y: b.y0 * HALF_H - 22 };
}
