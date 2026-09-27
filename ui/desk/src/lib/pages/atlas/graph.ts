/**
 * 관계망(plan/UI.md §21.1) 화면 논리 — 순수 함수만.
 *
 * - **그래프 두 모양**: 섹터 중심(섹터 → 국장 분야 · 미장 분야 → 각 분야 선두 3, 국장↔미장 대응 분야 점선) ·
 *   종목 중심(섹터 → 분야 → 동료 종목, 섹터 ETF 소속, 다른 시장 대응 분야와 그 선두, 연계 자산).
 *   좌표는 그림 좌표일 뿐 값이 아니다. 선은 서버가 준 관계(`edge_kinds` 의 종류)만 — 세기·거리로 무엇도 흉내 내지 않는다.
 * - **선택과 중심은 다르다**(대표님 2026-09-27): 노드 클릭 = 선택(`select`) — 옆 패널이 그 노드 정보를 보이고 닿는 선만 강조,
 *   중심은 그대로. 중심 이동은 [중심으로](`center`)로만.
 * - **색 = 서버 값의 표현**: 상대강도 차(%p) 부호·크기 3단(범례에 기준). 값이 없으면 `none`(회색) — 0 으로 칠하지 않는다.
 */
import type { AtlasMarket, GroupRsRow, PeerRsRow, RelationshipGraphData, SectorTreeData, TreeField, TreePeer } from '../../data/atlas';

// ───────────────────────────── 노드 id ─────────────────────────────

export const sectorNode = (id: string): string => `S:${id}`;
export const fieldNode = (id: string): string => `F:${id}`;
export const instNode = (market: AtlasMarket, code: string): string => `I:${market}:${code}`;
export const fundNode = (market: AtlasMarket, id: string): string => `E:${market}:${id}`;
export const linkedNode = (relationId: string): string => `L:${relationId}`;

/** 노드 id → 종목(`I:` 만). */
export function parseInstNode(id: string): { market: AtlasMarket; code: string } | null {
  const m = /^I:(KR|US):(.+)$/.exec(id);
  return m ? { market: m[1] as AtlasMarket, code: m[2] } : null;
}

// ───────────────────────────── 선택 · 중심 ─────────────────────────────

export type Focus = { kind: 'sector'; id: string } | { kind: 'instrument'; market: AtlasMarket; code: string };

export interface GraphView {
  /** 캔버스가 무엇을 중심으로 그려졌나 — [중심으로]만 바꾼다. */
  focus: Focus | null;
  /** 옆 패널이 보이는 노드(없으면 중심 노드). */
  selected: string | null;
}

/** 노드 클릭 = 선택만. 같은 노드를 다시 누르면 선택을 푼다. 중심은 바꾸지 않는다. */
export function select(view: GraphView, node: string | null): GraphView {
  return { focus: view.focus, selected: node === null || view.selected === node ? null : node };
}

/** [중심으로] — 중심을 옮기고 선택은 새 중심 노드로. */
export function center(_view: GraphView, focus: Focus): GraphView {
  return { focus, selected: focusNode(focus) };
}

export function focusNode(focus: Focus): string {
  return focus.kind === 'sector' ? sectorNode(focus.id) : instNode(focus.market, focus.code);
}

export function sameFocus(a: Focus | null, b: Focus | null): boolean {
  if (a === null || b === null) return a === b;
  if (a.kind === 'sector' && b.kind === 'sector') return a.id === b.id;
  if (a.kind === 'instrument' && b.kind === 'instrument') return a.market === b.market && a.code === b.code;
  return false;
}

// ───────────────────────────── 색(값의 표현) ─────────────────────────────

export type Tone = 'up3' | 'up2' | 'up1' | 'down1' | 'down2' | 'down3' | 'none';

/** 범례 기준(%p) — 화면 표현 규칙이지 판정이 아니다. */
export const TONE_CUTS = [1, 5] as const;

export const TONE_LEGEND: { tone: Tone; label: string }[] = [
  { tone: 'up3', label: '+5%p 이상' },
  { tone: 'up2', label: '+1 ~ +5%p' },
  { tone: 'up1', label: '0 ~ +1%p' },
  { tone: 'down1', label: '−1 ~ 0%p' },
  { tone: 'down2', label: '−5 ~ −1%p' },
  { tone: 'down3', label: '−5%p 이하' },
  { tone: 'none', label: '값 없음(사유는 목록)' },
];

export function tone(value: number | null): Tone {
  if (value === null || !Number.isFinite(value)) return 'none';
  const a = Math.abs(value);
  const step = a >= TONE_CUTS[1] ? 3 : a >= TONE_CUTS[0] ? 2 : 1;
  return `${value >= 0 ? 'up' : 'down'}${step}` as Tone;
}

/** `+1.234%` · `−0.5%p` — 값이 없으면 null(호출자가 사유를 적는다). */
export function pctText(value: number | null, unit: '%' | '%p' = '%'): string | null {
  if (value === null || !Number.isFinite(value)) return null;
  const sign = value > 0 ? '+' : value < 0 ? '−' : '';
  return `${sign}${Math.abs(value).toLocaleString('ko-KR', { maximumFractionDigits: 2 })}${unit}`;
}

export function rsAt<T extends { window: number }>(rows: readonly T[], window: number): T | null {
  return rows.find((r) => r.window === window) ?? null;
}

// ───────────────────────────── 그래프 ─────────────────────────────

export type NodeKind = 'sector' | 'field' | 'instrument' | 'fund' | 'linked';

export interface GNode {
  id: string;
  kind: NodeKind;
  market: AtlasMarket | null;
  label: string;
  /** 둘째 줄(시장·원천 등) — 값이 아니라 이름. */
  sub: string | null;
  x: number;
  y: number;
  r: number;
  /** 색으로 보일 서버 값(%p)과 그 뜻. */
  value: number | null;
  valueMeaning: string | null;
  valueBlank: string | null;
  code: string | null;
  center: boolean;
}

export type EdgeKindCode = 'IN_SECTOR' | 'IN_FIELD' | 'CROSS_MARKET_FIELD' | 'SECTOR_ETF' | 'LINKED';

export interface GEdge {
  id: string;
  kind: EdgeKindCode;
  a: string;
  b: string;
  dashed: boolean;
  /** 선의 근거 문장(대응 분야 근거 · 연계 근거 등). */
  basis: string | null;
}

export interface Graph {
  width: number;
  height: number;
  nodes: GNode[];
  edges: GEdge[];
  /** 그리지 못한 것(분야 수 상한 밖 등) — 옆 목록으로 보인다. */
  hidden: { fields: TreeField[]; externalEdges: { field: string; other: string; basis: string }[] };
}

export type Scope = 'both' | 'KR' | 'US';

/** 섹터 중심 그림에서 시장 한쪽에 그리는 분야 수 상한(대응선이 있는 분야는 늘 그린다). */
export const FIELDS_PER_SIDE = 12;
const ROW = 64;

function node(partial: Partial<GNode> & Pick<GNode, 'id' | 'kind' | 'label' | 'x' | 'y'>): GNode {
  return { market: null, sub: null, r: 7, value: null, valueMeaning: null, valueBlank: null, code: null, center: false, ...partial };
}

function peerNode(market: AtlasMarket, p: TreePeer, window: number, x: number, y: number, center = false): GNode {
  const rs: PeerRsRow | null = rsAt(p.rs, window);
  return node({
    id: instNode(market, p.code),
    kind: 'instrument',
    market,
    label: p.name,
    sub: p.code,
    x,
    y,
    r: center ? 10 : 5,
    value: rs?.vs_field_pct ?? null,
    valueMeaning: '종목 vs 분야',
    valueBlank: rs?.blank_reason ?? (rs && rs.return_pct !== null && rs.vs_field_pct === null ? '분야 수익률 없음(구성 종목 부족)' : null),
    code: p.code,
    center,
  });
}

function fieldValue(f: { rs: GroupRsRow[] }, window: number): { value: number | null; blank: string | null } {
  const rs = rsAt(f.rs, window);
  return { value: rs?.vs_sector_pct ?? null, blank: rs?.blank_reason ?? (rs && rs.vs_sector_pct === null ? '섹터 수익률 없음' : null) };
}

/**
 * 섹터 중심 — 가운데 섹터, 왼쪽 국장 분야, 오른쪽 미장 분야, 각 분야 바깥에 선두 3. 한쪽 분야가 많으면 대응선이 있는
 * 분야 먼저, 그다음 서버 순서(시총 합 큰 순)로 `FIELDS_PER_SIDE` 까지 그리고 나머지는 `hidden` 목록.
 */
export function sectorGraph(tree: SectorTreeData, sectorId: string, scope: Scope, window: number): Graph {
  const sector = tree.sectors.find((s) => s.id === sectorId) ?? null;
  const width = 980;
  const edgeEnds = new Set(tree.field_edges.flatMap((e) => [e.a, e.b]));
  const side = (market: AtlasMarket): { shown: TreeField[]; hidden: TreeField[] } => {
    if (scope !== 'both' && scope !== market) return { shown: [], hidden: [] };
    const all = tree.fields.filter((f) => f.market === market && f.sector === sectorId);
    const paired = all.filter((f) => edgeEnds.has(f.id));
    const rest = all.filter((f) => !edgeEnds.has(f.id));
    const room = Math.max(FIELDS_PER_SIDE - paired.length, 0);
    const shownIds = new Set([...paired, ...rest.slice(0, room)].map((f) => f.id));
    return { shown: all.filter((f) => shownIds.has(f.id)), hidden: all.filter((f) => !shownIds.has(f.id)) };
  };
  const kr = side('KR');
  const us = side('US');
  const rows = Math.max(kr.shown.length, us.shown.length, 1);
  const height = rows * ROW + 80;
  const cx = width / 2;
  const nodes: GNode[] = [];
  const edges: GEdge[] = [];
  const sid = sectorNode(sectorId);
  nodes.push(node({ id: sid, kind: 'sector', label: sector?.name ?? sectorId, sub: sector?.us_sector ?? null, x: cx, y: height / 2, r: 14, center: true }));
  const place = (market: AtlasMarket, list: TreeField[], fieldX: number, leaderX: number) => {
    const top = height / 2 - ((list.length - 1) * ROW) / 2;
    list.forEach((f, i) => {
      const y = top + i * ROW;
      const v = fieldValue(f, window);
      const fid = fieldNode(f.id);
      nodes.push(node({ id: fid, kind: 'field', market, label: f.name, sub: `${market === 'KR' ? '국장' : '미장'} · ${f.count.toLocaleString('ko-KR')}종목`, x: fieldX, y, r: 9, value: v.value, valueMeaning: '분야 vs 섹터', valueBlank: v.blank }));
      edges.push({ id: `IN_SECTOR:${f.id}`, kind: 'IN_SECTOR', a: sid, b: fid, dashed: false, basis: null });
      f.leaders.forEach((p, k) => {
        const leader = peerNode(market, p, window, leaderX, y + (k - (f.leaders.length - 1) / 2) * 18);
        if (!nodes.some((n) => n.id === leader.id)) nodes.push(leader);
        edges.push({ id: `IN_FIELD:${f.id}:${p.code}`, kind: 'IN_FIELD', a: fid, b: leader.id, dashed: false, basis: null });
      });
    });
  };
  place('KR', kr.shown, cx - 230, cx - 400);
  place('US', us.shown, cx + 230, cx + 400);
  const drawn = new Set(nodes.map((n) => n.id));
  const externalEdges: Graph['hidden']['externalEdges'] = [];
  for (const e of tree.field_edges) {
    const a = fieldNode(e.a);
    const b = fieldNode(e.b);
    if (drawn.has(a) && drawn.has(b)) {
      edges.push({ id: `CROSS:${e.a}:${e.b}`, kind: 'CROSS_MARKET_FIELD', a, b, dashed: true, basis: e.basis });
    } else if (drawn.has(a) || drawn.has(b)) {
      externalEdges.push({ field: drawn.has(a) ? e.a : e.b, other: drawn.has(a) ? e.b : e.a, basis: e.basis });
    }
  }
  return { width, height, nodes, edges, hidden: { fields: [...kr.hidden, ...us.hidden], externalEdges } };
}

/**
 * 종목 중심 — 섹터 → 분야 → 동료(선두 먼저, 그 아래 순서 그대로), 섹터 ETF 소속, 다른 시장 대응 분야와 선두, 연계 자산.
 * `rel` 은 2단계 응답(동료·대응 분야가 실린다).
 */
export function instrumentGraph(rel: RelationshipGraphData, window: number, tree: SectorTreeData | null): Graph {
  const width = 980;
  const market = rel.market;
  const me = instNode(market, rel.center.code);
  const peers = [...rel.field_peers.leaders, ...rel.field_peers.below];
  if (!peers.some((p) => p.code === rel.center.code)) {
    const mine = rsAt(rel.rs?.windows ?? [], window);
    peers.push({
      code: rel.center.code,
      name: rel.center.name,
      mcap: rel.center.mcap,
      is_center: true,
      rs: mine ? [{ window, return_pct: mine.return_pct, vs_field_pct: mine.vs_field_pct, blank_reason: mine.blank_reason }] : [],
    });
  }
  const cps = rel.counterparts;
  const extras = (rel.memberships.some((m) => m.kind === 'SECTOR_ETF') ? 1 : 0) + rel.links.length;
  const rightRows = cps.length * 4 + extras;
  const height = Math.max(peers.length * 30, rightRows * 26, 5 * 30) + 100;
  const midY = height / 2;
  const nodes: GNode[] = [];
  const edges: GEdge[] = [];
  const mine = rsAt(rel.rs?.windows ?? [], window);
  // 경로: 섹터 → 분야.
  const fieldId = rel.path.field ? fieldNode(rel.path.field.id) : null;
  const sectorId = rel.path.sector ? sectorNode(rel.path.sector.id) : null;
  if (sectorId && rel.path.sector) {
    const sectorMarket = mine?.sector_vs_market_pct ?? null;
    nodes.push(node({ id: sectorId, kind: 'sector', label: rel.path.sector.name, sub: `섹터 · ${market === 'KR' ? '국장' : '미장'} 부분`, x: 70, y: midY, r: 12, value: sectorMarket, valueMeaning: '섹터 vs 시장', valueBlank: mine && sectorMarket === null ? '섹터 수익률 없음' : null }));
  }
  if (fieldId && rel.path.field) {
    const fv = mine?.field_vs_sector_pct ?? null;
    nodes.push(node({ id: fieldId, kind: 'field', market, label: rel.path.field.name, sub: `분야 · ${rel.field_peers.total.toLocaleString('ko-KR')}종목`, x: 240, y: midY, r: 10, value: fv, valueMeaning: '분야 vs 섹터', valueBlank: mine && fv === null ? '분야 또는 섹터 수익률 없음' : null }));
    if (sectorId) edges.push({ id: 'IN_SECTOR:path', kind: 'IN_SECTOR', a: sectorId, b: fieldId, dashed: false, basis: null });
  }
  // 동료 열(선두 먼저) — 중심 종목도 이 열의 한 자리.
  const top = midY - ((peers.length - 1) * 30) / 2;
  peers.forEach((p, i) => {
    const isMe = p.code === rel.center.code;
    const n = peerNode(market, p, window, 440, top + i * 30, isMe);
    n.sub = `${p.code}${rel.field_peers.leaders.some((l) => l.code === p.code) ? ' · 선두' : ''}`;
    nodes.push(n);
    if (fieldId) edges.push({ id: `IN_FIELD:${p.code}`, kind: 'IN_FIELD', a: fieldId, b: n.id, dashed: false, basis: null });
  });
  // 오른쪽: 대응 분야와 선두, 섹터 ETF, 연계.
  let y = 50;
  for (const cp of cps) {
    const cid = fieldNode(cp.field.id);
    const g = rsAt(cp.rs, window);
    nodes.push(node({ id: cid, kind: 'field', market: cp.field.market, label: cp.field.name, sub: `${cp.field.market === 'KR' ? '국장' : '미장'} 대응 분야 · ${cp.count.toLocaleString('ko-KR')}종목`, x: 700, y: y + 26, r: 9, value: g?.vs_sector_pct ?? null, valueMeaning: '분야 vs 섹터', valueBlank: g?.blank_reason ?? null }));
    if (fieldId) edges.push({ id: `CROSS:${cp.field.id}`, kind: 'CROSS_MARKET_FIELD', a: fieldId, b: cid, dashed: true, basis: cp.basis });
    cp.leaders.forEach((p, k) => {
      const n = peerNode(cp.field.market, p, window, 880, y + k * 26, false);
      if (!nodes.some((x) => x.id === n.id)) nodes.push(n);
      edges.push({ id: `IN_FIELD:${cp.field.id}:${p.code}`, kind: 'IN_FIELD', a: cid, b: n.id, dashed: false, basis: null });
    });
    y += Math.max(cp.leaders.length, 1) * 26 + 30;
  }
  for (const m of rel.memberships.filter((x) => x.kind === 'SECTOR_ETF')) {
    const other = m.sector !== null && rel.path.sector !== null && m.sector !== rel.path.sector.id;
    const sectorName = tree?.sectors.find((s) => s.id === m.sector)?.name ?? m.sector;
    const id = fundNode(market, m.id);
    nodes.push(node({ id, kind: 'fund', market, label: m.name ?? m.id, sub: other ? `섹터 ETF · 다른 섹터 ${sectorName}` : `섹터 ETF${sectorName ? ` · ${sectorName}` : ''}`, x: 700, y: y + 10, r: 8 }));
    edges.push({ id: `SECTOR_ETF:${m.id}`, kind: 'SECTOR_ETF', a: id, b: me, dashed: true, basis: m.source });
    y += 46;
  }
  for (const l of rel.links) {
    const id = linkedNode(l.relation_id);
    nodes.push(node({ id, kind: 'linked', market: l.other.market, label: l.other.name ?? l.other.code, sub: `연계 · ${l.label ?? l.relation_type ?? ''}`, x: 700, y: y + 10, r: 7, code: l.other.code }));
    edges.push({ id: `LINKED:${l.relation_id}`, kind: 'LINKED', a: me, b: id, dashed: false, basis: l.evidence_url });
    y += 46;
  }
  return { width, height: Math.max(height, y + 40), nodes, edges, hidden: { fields: [], externalEdges: [] } };
}

/** 선택한 노드와 그 이웃, 닿는 선. 선택이 없거나 그림에 없는 노드면 null(전부 보통으로). */
export function highlight(graph: Graph, selected: string | null): { nodes: Set<string>; edges: Set<string> } | null {
  if (selected === null || !graph.nodes.some((n) => n.id === selected)) return null;
  const nodes = new Set<string>([selected]);
  const edges = new Set<string>();
  for (const e of graph.edges) {
    if (e.a === selected || e.b === selected) {
      edges.add(e.id);
      nodes.add(e.a);
      nodes.add(e.b);
    }
  }
  return { nodes, edges };
}

/** 선택 노드의 이웃을 관계 종류별로(옆 패널 "이 노드와 이어진 것"). */
export function neighbours(graph: Graph, selected: string): { edge: GEdge; other: GNode }[] {
  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  const out: { edge: GEdge; other: GNode }[] = [];
  for (const e of graph.edges) {
    const otherId = e.a === selected ? e.b : e.b === selected ? e.a : null;
    const other = otherId === null ? undefined : byId.get(otherId);
    if (other) out.push({ edge: e, other });
  }
  return out;
}
