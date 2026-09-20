// 시장 지도 좌표 계산 — 동기 1회, 결정적(난수 없음).
//
// 2단 구조
//   1) 종목 = 섹터 안에서 **반지름을 아는 원 채우기**(d3 packSiblings, front-chain — 결정적).
//      반지름 ∝ √시총(전역 스케일, 상·하한), 시총 내림차순으로 넣으므로 대형주가 중심에 온다.
//      원끼리는 절대 겹치지 않는다(NODE_PAD 만큼 띄움). 시총 미수집은 항상 뒤(바깥) +
//      고정 소형 반지름 + 탈색 — 0 으로 강등하지 않는다.
//   2) 섹터 = 자식 원 전체를 감싸는 원(packEnclose) + 여백. 섹터 크기는 별도 스케일이 아니라
//      자식 종목 면적의 합에서 나온다(시총 정보는 이미 종목 원에 있다). 섹터끼리는 접점 패킹.
//
// 좌표계는 world unit. 시총 중앙값 종목의 반지름이 MEDIAN_R 이 되도록 스케일을 잡는다.

import { packEnclose, packSiblings } from 'd3-hierarchy';
import type { MapNode, MapSector, MarketMap } from './types';
import { nodeRgb, sectorHsl, sectorRgb, type Hsl, type Rgb } from './palette';

const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
const SECTOR_PAD = 0.9; // 섹터 원 사이 간격
const SECTOR_INNER_PAD = 0.6; // 가장 바깥 종목과 섹터 테두리 사이
const NODE_PAD = 0.07; // 종목 원 사이 최소 간격
/** 시총 중앙값 종목의 반지름(world) — 전역 스케일의 유일한 기준. */
const MEDIAN_R = 0.34;
const NODE_R_MIN = 0.16;
const NODE_R_MAX = 2.6;
const MISSING_R = 0.14;

export interface SectorLayout {
  id: string;
  code: string;
  name: string;
  market: 'KR' | 'US';
  x: number;
  y: number;
  r: number;
  /** 섹터 내부 종목 칸 크기의 중앙값(지름+간격, world unit) — LOD·선택 링 기준자 */
  spacing: number;
  count: number;
  mcap100m: number | null;
  mcapKnown: number;
  rgb: Rgb;
  hsl: Hsl;
}

export interface MapLayout {
  n: number;
  /** [x0,y0, x1,y1, ...] */
  positions: Float32Array;
  radii: Float32Array;
  /** rgba, 기본색(검색 디밍 전) */
  colors: Uint8Array;
  sectorOf: Int32Array;
  /** 시총 내림차순 노드 인덱스(미수집은 뒤). 라벨 예산 선정에 쓴다. */
  orderByMcap: Int32Array;
  sectors: SectorLayout[];
  sectorIndexById: Map<string, number>;
  /** [minX, minY, maxX, maxY] */
  bounds: [number, number, number, number];
  /** 종목 칸 간격의 노드-가중 중앙값 — LOD 임계의 기준자 */
  medianSpacing: number;
  /** 소문자 "이름 심볼 섹터명" — 검색용 */
  haystack: string[];
  ms: number;
}

interface Disc {
  x: number;
  y: number;
  r: number;
}

/**
 * 결정적 원 패킹(섹터용, 수십 개): 반지름 내림차순으로, 이미 놓인 두 원에 동시에 접하는 후보 중
 * 원점에 가장 가까운(동률이면 x,y 사전순) 자리를 고른다. O(k^3) 이어도 수 ms 다.
 */
function packDiscs(radii: number[], pad: number): Disc[] {
  const out: Disc[] = [];
  const eff = radii.map((r) => r + pad);
  let extent = 0;
  for (let i = 0; i < eff.length; i++) {
    const ri = eff[i];
    if (i === 0) {
      out.push({ x: 0, y: 0, r: ri });
      extent = ri;
      continue;
    }
    if (i === 1) {
      out.push({ x: eff[0] + ri, y: 0, r: ri });
      extent = Math.max(extent, eff[0] + 2 * ri);
      continue;
    }
    let best: Disc | null = null;
    let bestD = Infinity;
    for (let a = 0; a < out.length; a++) {
      const A = out[a];
      for (let b = a + 1; b < out.length; b++) {
        const B = out[b];
        const dx = B.x - A.x;
        const dy = B.y - A.y;
        const d = Math.hypot(dx, dy);
        if (d === 0) continue;
        const ra = A.r + ri;
        const rb = B.r + ri;
        if (d > ra + rb || d < Math.abs(ra - rb)) continue;
        const aa = (ra * ra - rb * rb + d * d) / (2 * d);
        const h2 = ra * ra - aa * aa;
        if (h2 < 0) continue;
        const h = Math.sqrt(h2);
        const mx = A.x + (aa * dx) / d;
        const my = A.y + (aa * dy) / d;
        const ox = (-dy / d) * h;
        const oy = (dx / d) * h;
        for (let s = 0; s < 2; s++) {
          const sign = s === 0 ? 1 : -1;
          const x = mx + sign * ox;
          const y = my + sign * oy;
          let ok = true;
          for (let k = 0; k < out.length; k++) {
            const C = out[k];
            if (Math.hypot(C.x - x, C.y - y) < C.r + ri - 1e-6) {
              ok = false;
              break;
            }
          }
          if (!ok) continue;
          const dist = Math.hypot(x, y);
          if (
            dist < bestD - 1e-9 ||
            (best !== null && Math.abs(dist - bestD) <= 1e-9 && (x < best.x - 1e-9 || (Math.abs(x - best.x) <= 1e-9 && y < best.y)))
          ) {
            bestD = dist;
            best = { x, y, r: ri };
          }
        }
      }
    }
    if (best === null) {
      // 접점 후보가 전무한 병리적 입력 — 바깥 링에 결정적으로 던진다.
      const ang = i * GOLDEN_ANGLE;
      const rad = extent + ri * 2;
      best = { x: Math.cos(ang) * rad, y: Math.sin(ang) * rad, r: ri };
    }
    out.push(best);
    extent = Math.max(extent, Math.hypot(best.x, best.y) + ri);
  }
  return out.map((d, i) => ({ x: d.x, y: d.y, r: radii[i] }));
}

function median(values: number[]): number {
  if (values.length === 0) return 1;
  const a = values.slice().sort((p, q) => p - q);
  const mid = a.length >> 1;
  return a.length % 2 ? a[mid] : (a[mid - 1] + a[mid]) / 2;
}

/** 시총 내림차순, 미수집 뒤, 동률은 심볼 사전순 — 완전 결정적. */
function compareNodes(nodes: MapNode[], a: number, b: number): number {
  const ma = nodes[a].mcap_100m;
  const mb = nodes[b].mcap_100m;
  if (ma === null && mb !== null) return 1;
  if (mb === null && ma !== null) return -1;
  if (ma !== null && mb !== null && ma !== mb) return mb - ma;
  return nodes[a].id < nodes[b].id ? -1 : nodes[a].id > nodes[b].id ? 1 : 0;
}

export function buildLayout(map: MarketMap): MapLayout {
  const t0 = performance.now();
  const nodes = map.nodes;
  const n = nodes.length;

  const metaById = new Map<string, MapSector>();
  for (const s of map.sectors) metaById.set(s.id, s);

  // 1) 섹터별 노드 묶기(등장 순서 보존 → 결정적)
  const groups = new Map<string, number[]>();
  const sectorOrder: string[] = [];
  for (let i = 0; i < n; i++) {
    const sid = nodes[i].sector_id;
    let g = groups.get(sid);
    if (g === undefined) {
      g = [];
      groups.set(sid, g);
      sectorOrder.push(sid);
    }
    g.push(i);
  }

  // 2) 종목 반지름 — 전역 √시총 스케일(중앙값 종목 = MEDIAN_R), 상·하한, 미수집 고정 소형
  const radii = new Float32Array(n);
  {
    const roots: number[] = [];
    for (let i = 0; i < n; i++) {
      const m = nodes[i].mcap_100m;
      if (m !== null && m > 0) roots.push(Math.sqrt(m));
    }
    const k = MEDIAN_R / median(roots);
    for (let i = 0; i < n; i++) {
      const m = nodes[i].mcap_100m;
      radii[i] = m !== null && m > 0 ? Math.min(NODE_R_MAX, Math.max(NODE_R_MIN, k * Math.sqrt(m))) : MISSING_R;
    }
  }

  // 3) 섹터 안 원 채우기 — 시총 내림차순으로 넣어 대형주가 중심, 미수집은 바깥
  interface Packed {
    id: string;
    code: string;
    name: string;
    market: 'KR' | 'US';
    count: number;
    mcap100m: number | null;
    mcapKnown: number;
    r: number;
    spacing: number;
    members: number[];
    /** 섹터 중심 기준 상대 좌표 */
    local: Float32Array;
  }

  const packed: Packed[] = [];
  for (const sid of sectorOrder) {
    const members = (groups.get(sid) as number[]).slice().sort((a, b) => compareNodes(nodes, a, b));
    const meta = metaById.get(sid);
    const market: 'KR' | 'US' = meta ? meta.market : nodes[members[0]].analysis_market;
    const circles = members.map((i) => ({ r: radii[i] + NODE_PAD, x: 0, y: 0 }));
    packSiblings(circles);
    const enclose = packEnclose(circles);
    const local = new Float32Array(members.length * 2);
    const cells: number[] = [];
    for (let k = 0; k < members.length; k++) {
      local[k * 2] = circles[k].x - enclose.x;
      local[k * 2 + 1] = circles[k].y - enclose.y;
      cells.push(circles[k].r * 2);
    }
    packed.push({
      id: sid,
      code: meta ? meta.code : sid.split(':')[1] ?? sid,
      name: meta ? meta.name : sid,
      market,
      count: members.length,
      mcap100m: meta ? meta.mcap_100m : null,
      mcapKnown: meta ? meta.mcap_known : 0,
      r: enclose.r + SECTOR_INNER_PAD,
      spacing: median(cells),
      members,
      local,
    });
  }

  // 4) 섹터 패킹(KR·US 따로) 후 US 를 KR 오른쪽으로 평행이동
  const placeGroup = (group: Packed[]): [SectorLayout[], Packed[]] => {
    const sorted = group.slice().sort((a, b) => (b.r - a.r) || (a.id < b.id ? -1 : 1));
    const discs = packDiscs(sorted.map((d) => d.r), SECTOR_PAD);
    const placed = sorted.map((d, i): SectorLayout => ({
      id: d.id,
      code: d.code,
      name: d.name,
      market: d.market,
      x: discs[i].x,
      y: discs[i].y,
      r: d.r,
      spacing: d.spacing,
      count: d.count,
      mcap100m: d.mcap100m,
      mcapKnown: d.mcapKnown,
      rgb: sectorRgb(d.name, d.market, d.code),
      hsl: sectorHsl(d.name, d.market, d.code),
    }));
    return [placed, sorted];
  };

  const [krPlaced, krSorted] = placeGroup(packed.filter((d) => d.market === 'KR'));
  const [usPlaced, usSorted] = placeGroup(packed.filter((d) => d.market === 'US'));

  const extentOf = (list: SectorLayout[]) => {
    // 노드 0건(소스 전부 부재)이면 ±Infinity 가 NaN 뷰로 번진다 — 단위 사각형으로 정규화.
    if (list.length === 0) return { minX: 0, maxX: 1, minY: 0, maxY: 1 };
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const s of list) {
      minX = Math.min(minX, s.x - s.r);
      maxX = Math.max(maxX, s.x + s.r);
      minY = Math.min(minY, s.y - s.r);
      maxY = Math.max(maxY, s.y + s.r);
    }
    return { minX, maxX, minY, maxY };
  };

  if (krPlaced.length > 0 && usPlaced.length > 0) {
    const kr = extentOf(krPlaced);
    const us = extentOf(usPlaced);
    const gap = Math.max(6, (kr.maxX - kr.minX) * 0.07);
    const dx = kr.maxX + gap - us.minX;
    const dy = (kr.minY + kr.maxY) / 2 - (us.minY + us.maxY) / 2;
    for (const s of usPlaced) {
      s.x += dx;
      s.y += dy;
    }
  }

  const sectors = [...krPlaced, ...usPlaced];
  const sectorPacked = [...krSorted, ...usSorted];
  const sectorIndexById = new Map<string, number>();
  sectors.forEach((s, i) => sectorIndexById.set(s.id, i));

  // 5) 절대 좌표·색·검색 문자열
  const positions = new Float32Array(n * 2);
  const colors = new Uint8Array(n * 4);
  const sectorOf = new Int32Array(n);
  const haystack = new Array<string>(n);

  for (let si = 0; si < sectors.length; si++) {
    const s = sectors[si];
    const p = sectorPacked[si];
    const hsl = s.hsl;
    const sectorNameLower = s.name.toLowerCase();
    for (let k = 0; k < p.members.length; k++) {
      const i = p.members[k];
      const nd = nodes[i];
      positions[i * 2] = s.x + p.local[k * 2];
      positions[i * 2 + 1] = s.y + p.local[k * 2 + 1];
      const known = nd.mcap_100m !== null && nd.mcap_100m > 0;
      const rgb = nodeRgb(hsl, known);
      colors[i * 4] = rgb[0];
      colors[i * 4 + 1] = rgb[1];
      colors[i * 4 + 2] = rgb[2];
      colors[i * 4 + 3] = 255;
      sectorOf[i] = si;
      haystack[i] = `${nd.name} ${nd.symbol} ${sectorNameLower}`.toLowerCase();
    }
  }

  const orderByMcap = new Int32Array(n);
  {
    const idx = new Array<number>(n);
    for (let i = 0; i < n; i++) idx[i] = i;
    idx.sort((a, b) => compareNodes(nodes, a, b));
    for (let i = 0; i < n; i++) orderByMcap[i] = idx[i];
  }

  const all = extentOf(sectors);
  const bounds: [number, number, number, number] = [all.minX, all.minY, all.maxX, all.maxY];

  // 노드-가중 칸 크기 중앙값(LOD 기준자)
  let medianSpacing = MEDIAN_R * 2;
  {
    const bySpacing = sectors.slice().sort((a, b) => a.spacing - b.spacing);
    const half = n / 2;
    let acc = 0;
    for (const s of bySpacing) {
      acc += s.count;
      if (acc >= half) {
        medianSpacing = s.spacing;
        break;
      }
    }
  }

  return {
    n,
    positions,
    radii,
    colors,
    sectorOf,
    orderByMcap,
    sectors,
    sectorIndexById,
    bounds,
    medianSpacing,
    haystack,
    ms: performance.now() - t0,
  };
}
