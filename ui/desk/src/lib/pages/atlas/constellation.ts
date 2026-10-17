/**
 * 관계망 그래프(plan/UI.md §21.2) 화면 논리 — 순수 함수만. 2026-10-18 부터 관계망 서브탭은 관계 포커스(`focus/`)이고, 이 모듈은 종목분석 관계·섹터 카드(InfoCard)가 쓴다.
 *
 * - **세계 좌표**: 서버 `ui.sector_graph.v1` 이 준 상대 좌표(종목 = 분야 중심 기준, 분야 = 묶음 중심 기준)를 그대로 더한다.
 *   화면이 정하는 것은 섹터 블록(국장 묶음 왼쪽 · 미장 묶음 오른쪽)을 줄바꿈으로 놓는 자리뿐 — 그림 좌표이지 값이 아니다.
 * - **색 = 서버 값의 표현**: 고른 창·기준(섹터 대비 · 분야 대비)의 %p 를 `graph.ts` `tone` 5단으로. 값이 없으면 `none`.
 * - **선택 ≠ 카메라**: 클릭은 선택(`lit` 계산)만, 카메라는 [그림에서 보기]·검색·[전체]만 옮긴다(`fitBox`).
 * - 선은 서버가 준 관계뿐(대응 분야 · 동일 발행사 · 연계 · 섹터 ETF 로 걸친 다른 섹터).
 */
import type { AtlasMarket, GraphRow, SectorGraphData } from '../../data/atlas';
import { tone, type Tone } from './graph';

export type Scope = 'both' | 'KR' | 'US';
export type ColorBasis = 'sector' | 'field';
export const WINDOW_INDEX: Record<number, 0 | 1> = { 20: 0, 60: 1 };

/** 블록 사이 · 묶음 사이 · 이름 줄 높이(세계 단위). */
const BLOCK_GAP = 6;
const CLUSTER_GAP = 3;
const LABEL_H = 4;

export interface WNode {
  market: AtlasMarket;
  row: GraphRow;
  /** 전역 분야 번호. */
  field: number;
  x: number;
  y: number;
  r: number;
}

export interface WField {
  market: AtlasMarket;
  /** 그 시장 문서의 분야 번호. */
  index: number;
  id: string;
  name: string;
  sector: string | null;
  x: number;
  y: number;
  r: number;
  /** 이 분야의 전역 종목 번호(서버 순서 = 시총 순). */
  members: number[];
  block: number;
}

export interface WCluster {
  market: AtlasMarket;
  sector: string | null;
  x: number;
  y: number;
  r: number;
}

export interface WBlock {
  sector: string | null;
  name: string;
  /** 왼쪽 위 · 폭 · 높이. */
  x: number;
  y: number;
  w: number;
  h: number;
  clusters: number[];
}

export interface WEdge {
  kind: 'CROSS_MARKET_FIELD' | 'SAME_ISSUER' | 'LINKED' | 'SPAN';
  /** 분야 선 = 전역 분야 번호, 종목 선 = 전역 종목 번호, SPAN = 종목 → 블록. */
  a: number;
  b: number;
  basis: string | null;
  url: string | null;
}

export interface World {
  nodes: WNode[];
  fields: WField[];
  clusters: WCluster[];
  blocks: WBlock[];
  /** 대응 분야(분야 ↔ 분야). */
  fieldEdges: WEdge[];
  /** 동일 발행사 · 연계(종목 ↔ 종목). */
  nodeEdges: WEdge[];
  /** 섹터 ETF 로 걸친 다른 섹터(종목 → 블록). */
  spanEdges: WEdge[];
  bounds: [number, number, number, number];
  byKey: Map<string, number>;
  fieldByKey: Map<string, number>;
  blockBySector: Map<string | null, number>;
  docs: { KR: SectorGraphData | null; US: SectorGraphData | null };
}

export const nodeKey = (market: AtlasMarket, code: string): string => `${market}:${code}`;
export const fieldKey = (market: AtlasMarket, id: string): string => `${market}:${id}`;

/**
 * 두 시장 문서로 세계를 만든다. 섹터 블록 = 선언 순서(두 문서의 `sectors` 는 같은 12개 · 같은 순서), 끝에 "섹터 없음".
 * 블록은 목표 폭(전체 넓이의 √ × 1.9)에서 줄바꿈 — 가로로 긴 화면에 맞춘 그림 배치다.
 */
export function buildWorld(kr: SectorGraphData | null, us: SectorGraphData | null, scope: Scope, aspect = 1.3): World {
  const docs = { KR: scope === 'US' ? null : kr, US: scope === 'KR' ? null : us };
  const order: (string | null)[] = [];
  for (const d of [docs.KR, docs.US]) for (const s of d?.sectors ?? []) if (!order.includes(s.id)) order.push(s.id);
  const sectorName = new Map<string | null, string>();
  for (const d of [docs.KR, docs.US]) for (const s of d?.sectors ?? []) sectorName.set(s.id, s.name);
  sectorName.set(null, '섹터 없음');
  order.push(null);

  type Pending = { sector: string | null; parts: { market: AtlasMarket; doc: SectorGraphData; cluster: number; r: number }[] };
  const pending: Pending[] = [];
  for (const sector of order) {
    const parts: Pending['parts'] = [];
    for (const market of ['KR', 'US'] as const) {
      const doc = docs[market];
      if (!doc) continue;
      const cluster = doc.clusters.findIndex((c) => c.sector === sector);
      if (cluster < 0) continue;
      parts.push({ market, doc, cluster, r: doc.clusters[cluster].r / doc.scale });
    }
    if (parts.length) pending.push({ sector, parts });
  }
  const size = pending.map((p) => {
    // 이름 줄이 옆 블록과 겹치지 않을 만큼(글자 수 × 1.6 단위)은 넓게.
    const label = [...(sectorName.get(p.sector) ?? '')].length * 1.6;
    const w = Math.max(p.parts.reduce((a, q) => a + q.r * 2, 0) + CLUSTER_GAP * Math.max(p.parts.length - 1, 0), label);
    const h = Math.max(...p.parts.map((q) => q.r * 2)) + LABEL_H;
    return { w, h };
  });
  const area = size.reduce((a, s) => a + (s.w + BLOCK_GAP) * (s.h + BLOCK_GAP), 0);
  // 목표 줄 폭 = 화면 비율(폭 ÷ 높이)에 맞춘 넓이의 √ — 전체 보기가 캔버스를 채우게.
  const target = Math.max(Math.sqrt(area * aspect) * 1.05, ...size.map((s) => s.w));

  const nodes: WNode[] = [];
  const fields: WField[] = [];
  const clusters: WCluster[] = [];
  const blocks: WBlock[] = [];
  const byKey = new Map<string, number>();
  const fieldByKey = new Map<string, number>();
  const blockBySector = new Map<string | null, number>();
  let cx = 0;
  let cy = 0;
  let rowH = 0;
  pending.forEach((p, i) => {
    const { w, h } = size[i];
    if (cx > 0 && cx + w > target) {
      cx = 0;
      cy += rowH + BLOCK_GAP;
      rowH = 0;
    }
    const block = blocks.length;
    const b: WBlock = { sector: p.sector, name: sectorName.get(p.sector) ?? p.sector ?? '섹터 없음', x: cx, y: cy, w, h, clusters: [] };
    blocks.push(b);
    blockBySector.set(p.sector, block);
    let px = cx;
    const midY = cy + LABEL_H + (h - LABEL_H) / 2;
    for (const part of p.parts) {
      const ccx = px + part.r;
      const c = clusters.length;
      clusters.push({ market: part.market, sector: p.sector, x: ccx, y: midY, r: part.r });
      b.clusters.push(c);
      const doc = part.doc;
      const k = doc.scale;
      for (const fi of doc.clusters[part.cluster].fields) {
        const f = doc.fields[fi];
        const g = fields.length;
        fields.push({ market: part.market, index: fi, id: f.id, name: f.name, sector: f.sector, x: ccx + f.x / k, y: midY + f.y / k, r: f.r / k, members: [], block });
        fieldByKey.set(fieldKey(part.market, f.id), g);
      }
      px += part.r * 2 + CLUSTER_GAP;
    }
    cx += w + BLOCK_GAP;
    rowH = Math.max(rowH, h);
  });
  for (const market of ['KR', 'US'] as const) {
    const doc = docs[market];
    if (!doc) continue;
    const k = doc.scale;
    for (const row of doc.rows) {
      const g = fieldByKey.get(fieldKey(market, doc.fields[row.field].id));
      if (g === undefined) continue;
      const f = fields[g];
      const i = nodes.length;
      nodes.push({ market, row, field: g, x: f.x + row.x / k, y: f.y + row.y / k, r: row.r / k });
      f.members.push(i);
      byKey.set(nodeKey(market, row.code), i);
    }
  }
  // 선: 대응 분야(두 문서가 같은 목록을 싣는다 — 한 번만) · 동일 발행사·연계(양 끝이 그림에 있을 때만) · 다른 섹터 걸침.
  const fieldEdges: WEdge[] = [];
  const seenPairs = new Set<string>();
  for (const d of [docs.KR, docs.US]) {
    for (const e of d?.field_edges ?? []) {
      const key = `${e.kr}|${e.us}`;
      if (seenPairs.has(key)) continue;
      seenPairs.add(key);
      const a = fieldByKey.get(fieldKey('KR', e.kr));
      const b = fieldByKey.get(fieldKey('US', e.us));
      if (a !== undefined && b !== undefined) fieldEdges.push({ kind: 'CROSS_MARKET_FIELD', a, b, basis: e.basis, url: null });
    }
  }
  const nodeEdges: WEdge[] = [];
  const seenEdges = new Set<string>();
  for (const d of [docs.KR, docs.US]) {
    for (const e of d?.edges ?? []) {
      // 관계망은 공시·발행사 근거 선만(동일 발행사·연계 자산) — 제3자 언어모델 추출인 공급·고객 선은 흐름 지도 '공급·경쟁 관계' 탭에서만 그린다
      // (관계망에도 넣을지는 대표님 시안 확인 뒤, b7 2026-10-08).
      if (e.kind !== 'SAME_ISSUER' && e.kind !== 'LINKED') continue;
      const key = `${e.kind}|${e.a.market}:${e.a.code}|${e.b.market}:${e.b.code}`;
      if (seenEdges.has(key)) continue;
      seenEdges.add(key);
      const a = byKey.get(nodeKey(e.a.market, e.a.code));
      const b = byKey.get(nodeKey(e.b.market, e.b.code));
      if (a !== undefined && b !== undefined) nodeEdges.push({ kind: e.kind, a, b, basis: e.basis, url: e.evidence_url });
    }
  }
  const spanEdges: WEdge[] = [];
  nodes.forEach((n, i) => {
    for (const s of n.row.spans ?? []) {
      const b = blockBySector.get(s);
      if (b !== undefined) spanEdges.push({ kind: 'SPAN', a: i, b, basis: null, url: null });
    }
  });
  let bounds: [number, number, number, number] = [0, 0, 1, 1];
  if (blocks.length) {
    bounds = [
      Math.min(...blocks.map((b) => b.x)),
      Math.min(...blocks.map((b) => b.y)),
      Math.max(...blocks.map((b) => b.x + b.w)),
      Math.max(...blocks.map((b) => b.y + b.h)),
    ];
  }
  return { nodes, fields, clusters, blocks, fieldEdges, nodeEdges, spanEdges, bounds, byKey, fieldByKey, blockBySector, docs };
}

// ───────────────────────────── 색 ─────────────────────────────

/** 종목 색 값(%p) — 고른 창·기준의 서버 값. */
export function nodeValue(row: GraphRow, window: number, basis: ColorBasis): number | null {
  const w = WINDOW_INDEX[window] ?? 0;
  return basis === 'field' ? row.vs_field[w] : row.vs_sector[w];
}

export function nodeTone(row: GraphRow, window: number, basis: ColorBasis): Tone {
  return tone(nodeValue(row, window, basis));
}

/** 톤 → 채움 불투명도(명도만 — 무채색 기조 안에서 색 면적을 최소로). */
export const TONE_ALPHA: Record<Tone, number> = { up3: 0.92, up2: 0.6, up1: 0.3, down1: 0.3, down2: 0.6, down3: 0.92, none: 0 };

// ───────────────────────────── 선택 ─────────────────────────────

export type Selection =
  | { kind: 'node'; index: number }
  | { kind: 'field'; index: number }
  | { kind: 'block'; index: number }
  | null;

/** 세계와 무관한 선택 이름 — 시장 범위를 바꿔도(세계를 다시 만들어도) 같은 것을 가리킨다. */
export type SelKey =
  | { kind: 'node'; market: AtlasMarket; code: string }
  | { kind: 'field'; market: AtlasMarket; id: string }
  | { kind: 'block'; sector: string | null }
  | null;

export function toKey(world: World, sel: Selection): SelKey {
  if (sel === null) return null;
  if (sel.kind === 'node') {
    const n = world.nodes[sel.index];
    return n ? { kind: 'node', market: n.market, code: n.row.code } : null;
  }
  if (sel.kind === 'field') {
    const f = world.fields[sel.index];
    return f ? { kind: 'field', market: f.market, id: f.id } : null;
  }
  const b = world.blocks[sel.index];
  return b ? { kind: 'block', sector: b.sector } : null;
}

export function toSel(world: World, key: SelKey): Selection {
  if (key === null) return null;
  if (key.kind === 'node') {
    const i = world.byKey.get(nodeKey(key.market, key.code));
    return i === undefined ? null : { kind: 'node', index: i };
  }
  if (key.kind === 'field') {
    const i = world.fieldByKey.get(fieldKey(key.market, key.id));
    return i === undefined ? null : { kind: 'field', index: i };
  }
  const i = world.blockBySector.get(key.sector);
  return i === undefined ? null : { kind: 'block', index: i };
}

export interface Lit {
  /** 진하게 그릴 종목(없으면 전부 보통). */
  nodes: Set<number>;
  fields: Set<number>;
  blocks: Set<number>;
  /** 강조할 선(fieldEdges · nodeEdges · spanEdges 의 번호, 종류별). */
  fieldEdges: Set<number>;
  nodeEdges: Set<number>;
  spanEdges: Set<number>;
}

/** 선택한 것과 이어진 것 — 종목: 그 분야 · 대응 분야 · 동일 발행사·연계 상대 · 걸친 섹터. 분야: 그 분야와 대응 분야. 블록: 그 섹터. */
export function lit(world: World, sel: Selection): Lit | null {
  if (sel === null) return null;
  const out: Lit = { nodes: new Set(), fields: new Set(), blocks: new Set(), fieldEdges: new Set(), nodeEdges: new Set(), spanEdges: new Set() };
  const addField = (f: number) => {
    out.fields.add(f);
    for (const m of world.fields[f]?.members ?? []) out.nodes.add(m);
  };
  const addCounterparts = (f: number) => {
    world.fieldEdges.forEach((e, i) => {
      if (e.a === f || e.b === f) {
        out.fieldEdges.add(i);
        out.fields.add(e.a === f ? e.b : e.a);
      }
    });
  };
  if (sel.kind === 'node') {
    const n = world.nodes[sel.index];
    if (!n) return null;
    addField(n.field);
    addCounterparts(n.field);
    out.nodes.add(sel.index);
    world.nodeEdges.forEach((e, i) => {
      if (e.a === sel.index || e.b === sel.index) {
        out.nodeEdges.add(i);
        out.nodes.add(e.a);
        out.nodes.add(e.b);
      }
    });
    world.spanEdges.forEach((e, i) => {
      if (e.a === sel.index) {
        out.spanEdges.add(i);
        out.blocks.add(e.b);
      }
    });
  } else if (sel.kind === 'field') {
    if (!world.fields[sel.index]) return null;
    addField(sel.index);
    addCounterparts(sel.index);
    for (const f of out.fields) for (const m of world.fields[f].members) out.nodes.add(m);
  } else {
    const b = world.blocks[sel.index];
    if (!b) return null;
    out.blocks.add(sel.index);
    world.fields.forEach((f, i) => {
      if (f.block === sel.index) addField(i);
    });
  }
  return out;
}

// ───────────────────────────── 카메라 ─────────────────────────────

export interface Camera {
  k: number;
  tx: number;
  ty: number;
}

/** 상자 [x0, y0, x1, y1] 를 화면(w × h)에 맞춘다(여백 6%). */
export function fitBox(box: readonly [number, number, number, number], w: number, h: number, maxK = 400): Camera {
  const bw = Math.max(box[2] - box[0], 1e-6);
  const bh = Math.max(box[3] - box[1], 1e-6);
  const k = Math.min(w / (bw * 1.06), h / (bh * 1.06), maxK);
  return { k, tx: w / 2 - ((box[0] + box[2]) / 2) * k, ty: h / 2 - ((box[1] + box[3]) / 2) * k };
}

/** 화면 점 (sx, sy) 를 고정한 채 배율을 `factor` 배. */
export function zoomAt(cam: Camera, sx: number, sy: number, factor: number, minK: number, maxK: number): Camera {
  const k = Math.min(Math.max(cam.k * factor, minK), maxK);
  const f = k / cam.k;
  return { k, tx: sx - (sx - cam.tx) * f, ty: sy - (sy - cam.ty) * f };
}

/** 선택의 상자(그림에서 보기) — 종목 = 그 분야, 분야 = 그 분야, 블록 = 블록. */
export function selectionBox(world: World, sel: Selection): [number, number, number, number] | null {
  if (sel === null) return null;
  if (sel.kind === 'block') {
    const b = world.blocks[sel.index];
    return b ? [b.x, b.y, b.x + b.w, b.y + b.h] : null;
  }
  const f = world.fields[sel.kind === 'node' ? (world.nodes[sel.index]?.field ?? -1) : sel.index];
  return f ? [f.x - f.r, f.y - f.r, f.x + f.r, f.y + f.r] : null;
}

// ───────────────────────────── 찾기 · 보조 ─────────────────────────────

/** 공간 격자(세계 단위 `cell`) — 점 근처 종목을 빨리 찾는다. */
export class Grid {
  private cells = new Map<number, number[]>();
  constructor(
    private readonly world: World,
    private readonly cell = 3,
  ) {
    world.nodes.forEach((n, i) => {
      const key = this.key(Math.floor(n.x / cell), Math.floor(n.y / cell));
      const list = this.cells.get(key);
      if (list) list.push(i);
      else this.cells.set(key, [i]);
    });
  }

  private key(cx: number, cy: number): number {
    return (cx + 32768) * 65536 + (cy + 32768);
  }

  /** (x, y) 를 덮는 종목 중 가장 작은 원(겹침이 없으니 보통 하나) — 화면 최소 반지름 `pad`(세계 단위) 로 손가락 여유. */
  hit(x: number, y: number, pad: number): number | null {
    const cx = Math.floor(x / this.cell);
    const cy = Math.floor(y / this.cell);
    let best: number | null = null;
    let bestD = Infinity;
    for (let dx = -1; dx <= 1; dx++) {
      for (let dy = -1; dy <= 1; dy++) {
        for (const i of this.cells.get(this.key(cx + dx, cy + dy)) ?? []) {
          const n = this.world.nodes[i];
          const d = Math.hypot(n.x - x, n.y - y);
          if (d <= Math.max(n.r, pad) && d - n.r < bestD) {
            best = i;
            bestD = d - n.r;
          }
        }
      }
    }
    return best;
  }
}

/** 점을 덮는 분야(가장 작은 원). */
export function fieldAt(world: World, x: number, y: number): number | null {
  let best: number | null = null;
  for (let i = 0; i < world.fields.length; i++) {
    const f = world.fields[i];
    if (Math.hypot(f.x - x, f.y - y) <= f.r && (best === null || f.r < world.fields[best].r)) best = i;
  }
  return best;
}

/** 점이 든 블록(이름 줄 포함). */
export function blockAt(world: World, x: number, y: number): number | null {
  const i = world.blocks.findIndex((b) => x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h);
  return i < 0 ? null : i;
}

/** 이름·코드 찾기(두 시장, 서버 순서, 최대 `limit`) — 화면 필터일 뿐 순위가 아니다. */
export function findNodes(world: World, query: string, limit = 12): number[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const out: number[] = [];
  const exact: number[] = [];
  for (let i = 0; i < world.nodes.length; i++) {
    const r = world.nodes[i].row;
    const code = r.code.toLowerCase();
    if (code === q) exact.push(i);
    else if (out.length < limit && (code.includes(q) || r.name.toLowerCase().includes(q))) out.push(i);
  }
  return [...exact, ...out].slice(0, limit);
}

/** 모노그램(로고가 없을 때의 표시 글자) — 국장 = 이름 첫 글자, 미장 = 티커 앞 두 글자. 표현일 뿐 값이 아니다. */
export function monogram(market: AtlasMarket, row: Pick<GraphRow, 'code' | 'name'>): string {
  if (market === 'US') return row.code.replace(/[^A-Z0-9]/g, '').slice(0, 2) || row.code.slice(0, 1);
  return [...row.name.trim()][0] ?? row.code.slice(0, 1);
}

/** 분야의 선두(서버 `leaders` 수 — 행 순서의 앞)와, 고른 창·기준 값으로 정렬한 강한·약한 종목(서버 값 정렬 — 표시만). */
export function fieldStandouts(world: World, f: number, window: number, basis: ColorBasis, n = 3): { leaders: number[]; strong: number[]; weak: number[] } {
  const field = world.fields[f];
  if (!field) return { leaders: [], strong: [], weak: [] };
  const doc = world.docs[field.market];
  const leaderCount = doc?.fields[field.index]?.leaders ?? 0;
  const leaders = field.members.slice(0, leaderCount);
  const valued = field.members.filter((m) => nodeValue(world.nodes[m].row, window, basis) !== null);
  valued.sort((a, b) => (nodeValue(world.nodes[b].row, window, basis) ?? 0) - (nodeValue(world.nodes[a].row, window, basis) ?? 0));
  const strong = valued.slice(0, n);
  const weak = valued.length > n ? valued.slice(-n).reverse() : [];
  return { leaders, strong, weak: weak.filter((m) => !strong.includes(m)) };
}
