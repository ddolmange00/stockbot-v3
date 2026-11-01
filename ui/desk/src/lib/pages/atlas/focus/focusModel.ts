/**
 * 관계 포커스(DESK-1018 §3.2, 정민님 2026-10-18 결정 9 "관련 없는 원 제거 · 관계 종류별 배치") — 한 종목과 관계가 있는 종목만 모은다.
 * 순수 함수: 서버가 준 관계(`ui.sector_graph.v1` edges — 같은 발행사·연계 자산, `ui.relationship_graph.v1` 의
 * 공급·고객 선(`supply_edges`) · 같은 분야 동료 · 국장↔미장 대응 · 테마 동료)를 종류별 구역으로 나눌 뿐, 관계를 새로 만들거나 세기를 매기지 않는다.
 * 구역 = 공급사(왼쪽) · 고객(오른쪽) · 같은 분야(위) · 테마(아래) · 같은 발행사·연계 자산(가운데 가까이) · 대응 시장 분야(오른쪽 위).
 */
import type { AtlasMarket, RelationshipGraphData, SectorGraphData } from '../../../data/atlas';
import type { FetchError } from '../../../data/protocol';

/**
 * 관계 포커스가 지금 그릴 것 — 지도 문서(`ui.sector_graph.v1`)가 없고 그 주제가 실패했으면 그 오류(다시 시도와 함께).
 * 뼈대(받는 중)로 오류를 숨기지 않는다: 2026-11-01 국장 지도 문서가 '형식 불일치'로 실패하자(재시도 없음) 관계망은
 * 뼈대만 끝없이 그려 "느리다"로 보였다(DESK-1101 P0-2). 지도 문서가 있으면 관계 응답의 오류, 없으면 받는 중.
 */
export type FocusPhase = { kind: 'doc-error'; error: FetchError } | { kind: 'rel-error'; message: string } | { kind: 'loading' } | { kind: 'ready' };

export function focusPhase(hasDoc: boolean, docError: FetchError | null, relError: string | null, hasModel: boolean): FocusPhase {
  if (!hasDoc) return docError !== null ? { kind: 'doc-error', error: docError } : { kind: 'loading' };
  if (relError !== null) return { kind: 'rel-error', message: relError };
  return hasModel ? { kind: 'ready' } : { kind: 'loading' };
}

export type Zone = 'center' | 'supplier' | 'customer' | 'peer' | 'theme' | 'near' | 'cross';

export interface FocusNode {
  key: string;
  market: AtlasMarket;
  code: string;
  name: string;
  zone: Zone;
  /** 원 크기 원천(시총, 단위는 시장마다 — 시장 사이 비교 안 함). 없으면 null. */
  mcap: number | null;
  /** 관계를 말하는 문장(출처·기준). */
  basis: string;
  /** 선 굵기 원천 — 공시가 밝힌 비중(%) · 테마 비중(bp ÷ 100) 등 서버 값, 없으면 null. */
  strength: number | null;
}

export interface FocusModel {
  center: FocusNode;
  nodes: FocusNode[];
  /** 종류별로 서버가 더 가진 수(상한에 잘린 것). */
  cut: Partial<Record<Zone, number>>;
}

/** 구역마다 그리는 최대 수(DESK-1018 §6.1 [U] 12, 전체 ≤ 80). */
export const PER_ZONE = 12;

const keyOf = (market: AtlasMarket, code: string) => `${market}:${code}`;

export function focusModel(doc: SectorGraphData, rel: RelationshipGraphData, perZone = PER_ZONE): FocusModel {
  const market = rel.market;
  const code = rel.code;
  const rowOf = new Map(doc.rows.map((r) => [r.code, r]));
  const center: FocusNode = {
    key: keyOf(market, code),
    market,
    code,
    name: rel.center.name ?? rowOf.get(code)?.name ?? code,
    zone: 'center',
    mcap: rowOf.get(code)?.mcap ?? null,
    basis: '중심 종목',
    strength: null,
  };
  const zones: Record<Exclude<Zone, 'center'>, FocusNode[]> = { supplier: [], customer: [], peer: [], theme: [], near: [], cross: [] };
  const seen = new Set<string>([center.key]);
  const add = (zone: Exclude<Zone, 'center'>, n: Omit<FocusNode, 'zone' | 'key'>) => {
    const key = keyOf(n.market, n.code);
    if (seen.has(key)) return;
    seen.add(key);
    zones[zone].push({ ...n, key, zone });
  };
  const mcapOf = (m: AtlasMarket, c: string) => (m === doc.market ? (rowOf.get(c)?.mcap ?? null) : null);

  // 공급·고객 — a 가 파는 쪽, b 가 사는 쪽(서버 규칙). 중심이 사는 쪽이면 상대는 공급사, 파는 쪽이면 고객.
  // 이 종목에 닿는 선만 관계 응답(`supply_edges`)이 싣는다 — 지도 문서는 2026-11-01 부터 공급·고객 선이 없다.
  for (const e of rel.supply_edges) {
    if (e.kind !== 'SUPPLY_CHAIN' && e.kind !== 'CUSTOMER') continue;
    const strength = e.weight_pct === null ? null : Number(e.weight_pct);
    if (e.b.code === code && e.b.market === market) {
      add('supplier', { market: e.a.market, code: e.a.code, name: e.a.name ?? e.a.code, mcap: mcapOf(e.a.market, e.a.code), basis: e.basis ?? '', strength: Number.isFinite(strength) ? strength : null });
    } else if (e.a.code === code && e.a.market === market) {
      add('customer', { market: e.b.market, code: e.b.code, name: e.b.name ?? e.b.code, mcap: mcapOf(e.b.market, e.b.code), basis: e.basis ?? '', strength: Number.isFinite(strength) ? strength : null });
    }
  }
  // 같은 발행사 · 연계 자산 — 가운데 가까이.
  for (const e of doc.edges) {
    if (e.kind !== 'SAME_ISSUER' && e.kind !== 'LINKED') continue;
    const other = e.a.code === code && e.a.market === market ? e.b : e.b.code === code && e.b.market === market ? e.a : null;
    if (other) add('near', { market: other.market, code: other.code, name: other.name ?? other.code, mcap: mcapOf(other.market, other.code), basis: e.basis ?? '', strength: null });
  }
  for (const i of rel.issuers) add('near', { market: i.market, code: i.code, name: i.name ?? i.code, mcap: mcapOf(i.market, i.code), basis: i.basis, strength: null });
  // 같은 분야 동료 — 서버 순서(시총 큰 순).
  const fieldName = rel.path.field?.name ?? '같은 분야';
  for (const p of [...rel.field_peers.leaders, ...rel.field_peers.below]) {
    if (p.is_center || p.code === code) continue;
    add('peer', { market, code: p.code, name: p.name, mcap: p.mcap, basis: `같은 분야 — ${fieldName}`, strength: null });
  }
  // 국장↔미장 대응 분야의 대표 종목.
  for (const c of rel.counterparts) {
    for (const p of c.leaders) add('cross', { market: c.field.market, code: p.code, name: p.name, mcap: null, basis: `대응 분야 — ${c.field.name} · ${c.basis}`, strength: null });
  }
  // 테마 동료(테마 ETF 보유) — 테마 순서(중심의 비중 큰 순), 그 안은 서버 순서.
  for (const t of rel.themes) {
    for (const p of t.peers) add('theme', { market, code: p.code, name: p.name, mcap: mcapOf(market, p.code), basis: `테마 — ${t.ko}(ETF ${p.etfs}개가 담음${t.as_of ? `, ${t.as_of} 기준` : ''})`, strength: p.weight_bp / 100 });
  }
  const cut: Partial<Record<Zone, number>> = {};
  const nodes: FocusNode[] = [];
  for (const [zone, list] of Object.entries(zones) as [Exclude<Zone, 'center'>, FocusNode[]][]) {
    if (list.length > perZone) cut[zone] = list.length - perZone;
    nodes.push(...list.slice(0, perZone));
  }
  return { center, nodes, cut };
}

/** 구역의 방향(라디안, 0 = 오른쪽, 시계 반대) — 공급사 왼쪽 · 고객 오른쪽 · 분야 위 · 테마 아래. */
export const ZONE_ANGLE: Record<Exclude<Zone, 'center'>, number> = {
  customer: 0,
  cross: Math.PI / 4,
  peer: Math.PI / 2,
  supplier: Math.PI,
  theme: (3 * Math.PI) / 2,
  near: (5 * Math.PI) / 4,
};

/** 구역 이름(범례). */
export const ZONE_LABEL: Record<Zone, string> = {
  center: '중심',
  supplier: '공급사(파는 쪽)',
  customer: '고객(사는 쪽)',
  peer: '같은 분야',
  theme: '같은 테마',
  near: '같은 발행사·연계 자산',
  cross: '국장↔미장 대응 분야',
};
