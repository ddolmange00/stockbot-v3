/**
 * 관계 포커스 배치 — d3-force(3.0.0, 정민님 10-18 승인)로 구역 방향 끌림 + 충돌 + 중심 링크. 그림 좌표일 뿐 값이 아니다.
 * 노드 ≤ 80 이라 한 번에 수렴시킨 뒤(틱 고정 수, 화면 애니메이션 없음) 좌표만 넘긴다 — 메인 스레드 50ms 넘는 작업 0 을 지키는 크기.
 */
import { forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY, type SimulationNodeDatum } from 'd3-force';
import { ZONE_ANGLE, type FocusModel, type FocusNode, type Zone } from './focusModel';

export interface Placed {
  node: FocusNode;
  x: number;
  y: number;
  r: number;
}

interface SimNode extends SimulationNodeDatum {
  i: number;
  r: number;
  zone: Zone;
}

/** 원 반지름 — 시총 제곱근에 비례(구역 안 최대 대비), 시총 없음 = 작은 고정 원. */
export function radii(model: FocusModel, rMin = 10, rMax = 30): number[] {
  const all = [model.center, ...model.nodes];
  const caps = all.map((n) => (n.mcap !== null && n.mcap > 0 ? Math.sqrt(n.mcap) : null));
  const max = Math.max(1, ...caps.filter((c): c is number => c !== null));
  return caps.map((c, i) => (i === 0 ? rMax + 6 : c === null ? rMin : rMin + ((rMax - rMin) * c) / max));
}

/** 수렴한 좌표(중심 = 0,0). `ticks` 는 고정 — 같은 입력이면 같은 그림(Math.random 은 d3 의 결정적 초기 배치를 쓴다). */
export function layoutFocus(model: FocusModel, radius = 260, ticks = 150): Placed[] {
  const rs = radii(model);
  const all = [model.center, ...model.nodes];
  const nodes: SimNode[] = all.map((n, i) => {
    if (i === 0) return { i, r: rs[i], zone: 'center', x: 0, y: 0, fx: 0, fy: 0 };
    const a = ZONE_ANGLE[n.zone as Exclude<Zone, 'center'>];
    // 시작 = 구역 방향 위(같은 구역은 각도로 조금씩 벌림) — 결정적.
    const k = all.slice(1, i).filter((m) => m.zone === n.zone).length;
    const spread = (k % 2 === 0 ? 1 : -1) * Math.ceil(k / 2) * 0.18;
    return { i, r: rs[i], zone: n.zone, x: Math.cos(a + spread) * radius, y: -Math.sin(a + spread) * radius };
  });
  const target = (n: SimNode, axis: 'x' | 'y') => {
    if (n.zone === 'center') return 0;
    const a = ZONE_ANGLE[n.zone as Exclude<Zone, 'center'>];
    const dist = n.zone === 'near' ? radius * 0.45 : radius;
    return axis === 'x' ? Math.cos(a) * dist : -Math.sin(a) * dist;
  };
  const links = nodes.slice(1).map((n) => ({ source: 0, target: n.i, distance: n.zone === 'near' ? radius * 0.45 : radius }));
  const sim = forceSimulation<SimNode>(nodes)
    .force('charge', forceManyBody<SimNode>().strength(-60))
    .force('collide', forceCollide<SimNode>((n) => n.r + 4).iterations(2))
    .force('link', forceLink<SimNode, { source: number; target: number; distance: number }>(links).id((n) => n.i).distance((l) => l.distance).strength(0.05))
    .force('x', forceX<SimNode>((n) => target(n, 'x')).strength(0.12))
    .force('y', forceY<SimNode>((n) => target(n, 'y')).strength(0.12))
    .stop();
  for (let t = 0; t < ticks; t += 1) sim.tick();
  return nodes.map((n) => ({ node: all[n.i], x: n.x ?? 0, y: n.y ?? 0, r: n.r }));
}
