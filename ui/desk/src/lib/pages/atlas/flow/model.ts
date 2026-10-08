/**
 * 흐름 지도(plan/UI.md §5.7.1) — 서버 값 → 화면 항목. 순수 함수만.
 *
 * 원천 = `ui.sector_graph.v1`(시장마다 한 문서 — 섹터 12 · 분야 · 전 종목의 창별 수익률·부모 대비·비중·걸침).
 * 화면은 값을 **고르고 정렬할 뿐 계산하지 않는다**(§21.3 4f 판정): x = 긴 창 부모 대비 %p, y = 짧은 창 부모 대비 %p,
 * 수익 분해 = 서버 조각 나열(합계도 서버 값). 사분면은 두 값의 부호 정의일 뿐 점수·등급이 아니다.
 * 상대 추세·추세 변화 시계열(꼬리·재생·체류)·지수 시계열은 생산자 뒤(§21.3 A·C) — 여기서 만들지 않는다.
 * 부모 안 비중(§21.3 I)은 단계마다 서버 `share_of_parent_bp` 그대로 — 이전 서버면 종목만(`w_field_bp`).
 * 5세션 창(§21.3 E)은 서버가 싣는 대로(종목 행 `w5`) — 이전 서버면 그 창이 없다.
 */
import type { AtlasMarket, GraphEdge, GraphGroupRs, GraphRow, SectorGraphData } from '../../../data/atlas';

/** 종목 행 `Pair` 의 창 순서(가드가 창 값으로 골라 [20, 60] 으로 담는다 — 5 는 `w5`). */
export const PAIR_WINDOWS = [20, 60] as const;

export type Level = 'MARKET' | 'SECTOR' | 'FIELD';
export type ItemKind = 'SECTOR' | 'FIELD' | 'INSTRUMENT';

/** 지금 보는 단계 — 섹터 id · 분야 번호(`fields` 의 자리). */
export interface FlowPath {
  sector: string | null;
  field: number | null;
}

export const ROOT: FlowPath = { sector: null, field: null };

export interface WindowValue {
  window: number;
  /** 그 창 수익률 %(서버). */
  ret: number | null;
  /** 부모 대비 %p(서버). */
  vs: number | null;
  /** 값이 없는 사유(서버 문장). */
  blank: string | null;
  /** 부모 안 자리(서버 순위 — 섹터·분야만). */
  rank: { rank: number; of: number } | null;
}

export interface FlowItem {
  /** 단계 안에서 고유한 열쇠 — `S:<id>` · `F:<번호>` · `I:<코드>`. */
  key: string;
  kind: ItemKind;
  /** 섹터 id · 분야 id · 종목 코드. */
  id: string;
  /** 문서 배열 자리(섹터 · 분야 · 행). */
  index: number;
  name: string;
  /** 종목만. */
  code: string | null;
  /** 창마다 값(서버 창 순서). */
  windows: WindowValue[];
  /** 그림 크기 원천 = 시총(종목) · 시총 합(섹터·분야) — 서버 값, 단위 `mcap_unit`. */
  mcap: number | null;
  /** 부모 안 비중 bp(서버 `share_of_parent_bp`). */
  shareBp: number | null;
  /** 비중이 없는 사유(서버 문장) — 이전 서버는 null. */
  shareBlank: string | null;
  /** 구성 종목 수(섹터·분야). */
  count: number | null;
  /** 섹터 ETF 편입으로 걸친 다른 선언 섹터 id(종목만). */
  spans: string[];
}

export interface LevelView {
  level: Level;
  market: AtlasMarket;
  /** 부모 — 시장이면 기준 종목 이름. */
  parent: { kind: 'MARKET' | 'SECTOR' | 'FIELD'; id: string; name: string };
  items: FlowItem[];
  /** 부모 자신의 창 수익률(시장 = 기준 종목 수익률). */
  parentWindows: { window: number; ret: number | null; blank: string | null }[];
}

const MARKET_WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };

/** 문서가 내는 창(오름차순) — 긴 창 = 마지막, 짧은 창 = 그 앞(§21.3 E 뒤 [5, 20, 60] 이 와도 x·y 는 60·20). */
export function windowsOf(doc: SectorGraphData): number[] {
  return doc.windows.map((w) => w.window).sort((a, b) => a - b);
}

export function axisWindows(doc: SectorGraphData): { long: number; short: number } {
  const ws = windowsOf(doc);
  const long = ws[ws.length - 1] ?? 60;
  const short = ws.length >= 2 ? (ws.includes(20) ? 20 : ws[ws.length - 2]) : long;
  return { long, short };
}

function groupWindow(rs: readonly GraphGroupRs[], window: number, vs: 'vs_market_pct' | 'vs_sector_pct'): WindowValue {
  const g = rs.find((r) => r.window === window) ?? null;
  if (!g) return { window, ret: null, vs: null, blank: '이 창 값 없음', rank: null };
  return {
    window,
    ret: g.return_pct,
    vs: g[vs],
    blank: g.blank_reason,
    rank: g.rank !== null && g.of !== null ? { rank: g.rank, of: g.of } : null,
  };
}

function pairAt<T>(pair: readonly [T, T] | null, window: number): T | null {
  if (!pair) return null;
  const i = PAIR_WINDOWS.indexOf(window as 20 | 60);
  return i < 0 ? null : pair[i];
}

/** 종목 행의 그 창 부모 대비 %p(서버) — 분야 대비 · 섹터 대비. 창 5 는 `w5`. */
export function rowVs(row: GraphRow, window: number, basis: 'vs_field' | 'vs_sector'): number | null {
  if (window === 5) return row.w5 ? row.w5[basis] : null;
  return pairAt(row[basis], window);
}

function rowWindow(doc: SectorGraphData, row: GraphRow, window: number): WindowValue {
  if (window === 5) {
    const w5 = row.w5;
    if (!w5) return { window, ret: null, vs: null, blank: '이 창 값 없음', rank: null };
    return { window, ret: w5.ret, vs: w5.vs_field, blank: w5.why !== null ? (doc.reasons[w5.why] ?? null) : null, rank: null };
  }
  const why = pairAt(row.why, window);
  return {
    window,
    ret: pairAt(row.ret, window),
    vs: pairAt(row.vs_field, window),
    blank: why !== null ? (doc.reasons[why] ?? null) : null,
    rank: null,
  };
}

/** 단계 하나의 항목들 — 서버 순서 그대로(정렬은 화면 선택). */
export function levelView(doc: SectorGraphData, path: FlowPath): LevelView {
  const ws = windowsOf(doc);
  const marketWindows = ws.map((w) => {
    const m = doc.windows.find((x) => x.window === w);
    return { window: w, ret: m?.market_return_pct ?? null, blank: m?.blank_reason ?? null };
  });
  if (path.field !== null && doc.fields[path.field]) {
    const f = doc.fields[path.field];
    const items: FlowItem[] = [];
    doc.rows.forEach((row, index) => {
      if (row.field !== path.field) return;
      items.push({
        key: `I:${row.code}`,
        kind: 'INSTRUMENT',
        id: row.code,
        index,
        name: row.name,
        code: row.code,
        windows: ws.map((w) => rowWindow(doc, row, w)),
        mcap: row.mcap,
        shareBp: row.share_of_parent_bp,
        shareBlank: null,
        count: null,
        spans: row.spans ?? [],
      });
    });
    return {
      level: 'FIELD',
      market: doc.market,
      parent: { kind: 'FIELD', id: f.id, name: f.name },
      items,
      parentWindows: ws.map((w) => {
        const g = groupWindow(f.rs, w, 'vs_sector_pct');
        return { window: w, ret: g.ret, blank: g.blank };
      }),
    };
  }
  if (path.sector !== null) {
    const s = doc.sectors.find((x) => x.id === path.sector);
    const items: FlowItem[] = [];
    doc.fields.forEach((f, index) => {
      if (f.sector !== path.sector) return;
      items.push({
        key: `F:${index}`,
        kind: 'FIELD',
        id: f.id,
        index,
        name: f.name,
        code: null,
        windows: ws.map((w) => groupWindow(f.rs, w, 'vs_sector_pct')),
        mcap: f.mcap_sum,
        shareBp: f.share_of_parent_bp,
        shareBlank: f.share_blank_reason,
        count: f.count,
        spans: [],
      });
    });
    return {
      level: 'SECTOR',
      market: doc.market,
      parent: { kind: 'SECTOR', id: path.sector, name: s?.name ?? path.sector },
      items,
      parentWindows: ws.map((w) => {
        const g = s ? groupWindow(s.rs, w, 'vs_market_pct') : null;
        return { window: w, ret: g?.ret ?? null, blank: g?.blank ?? '섹터 없음' };
      }),
    };
  }
  return {
    level: 'MARKET',
    market: doc.market,
    parent: { kind: 'MARKET', id: doc.market, name: `${MARKET_WORD[doc.market]} 전체` },
    items: doc.sectors.map((s, index) => ({
      key: `S:${s.id}`,
      kind: 'SECTOR' as const,
      id: s.id,
      index,
      name: s.name,
      code: null,
      windows: ws.map((w) => groupWindow(s.rs, w, 'vs_market_pct')),
      mcap: s.mcap_sum,
      shareBp: s.share_of_parent_bp,
      shareBlank: s.share_blank_reason,
      count: s.count,
      spans: [],
    })),
    parentWindows: marketWindows,
  };
}

/** 비중 bp → 글자(0 < bp < 10 은 "0.1% 미만" — 0% 로 보이지 않게). */
export function shareText(bp: number | null): string | null {
  if (bp === null) return null;
  if (bp > 0 && bp < 10) return '0.1% 미만';
  return `${(bp / 100).toLocaleString('ko-KR', { maximumFractionDigits: bp < 100 ? 2 : 1 })}%`;
}

export function valueAt(item: FlowItem, window: number): WindowValue | null {
  return item.windows.find((w) => w.window === window) ?? null;
}

/** 그림 좌표 — x = 긴 창 부모 대비, y = 짧은 창 부모 대비(둘 다 서버 값, 없으면 null). */
export function coords(item: FlowItem, axes: { long: number; short: number }): { x: number | null; y: number | null } {
  return { x: valueAt(item, axes.long)?.vs ?? null, y: valueAt(item, axes.short)?.vs ?? null };
}

export type Quadrant = 'LEAD' | 'WEAK' | 'LAG' | 'IMPR';

/** 사분면 = 두 부모 대비 값의 부호 정의(0 은 강한 쪽). 값이 하나라도 없으면 null. */
export function quadrantOf(x: number | null, y: number | null): Quadrant | null {
  if (x === null || y === null || !Number.isFinite(x) || !Number.isFinite(y)) return null;
  if (x >= 0) return y >= 0 ? 'LEAD' : 'WEAK';
  return y >= 0 ? 'IMPR' : 'LAG';
}

export function quadrantWords(q: Quadrant, axes: { long: number; short: number }): { name: string; sub: string } {
  const L = `${axes.long}세션`;
  const S = `${axes.short}세션`;
  switch (q) {
    case 'LEAD':
      return { name: '선도', sub: `${L}도 ${S}도 기준보다 강함` };
    case 'WEAK':
      return { name: '약화', sub: `${L}은 강하나 ${S}은 기준보다 약함` };
    case 'LAG':
      return { name: '침체', sub: `${L}도 ${S}도 기준보다 약함` };
    case 'IMPR':
      return { name: '개선', sub: `${L}은 약하나 ${S}은 기준보다 강함` };
  }
}

export type SortKey = 'long' | 'short' | 'mcap';

/** 순위 정렬 — 값의 순서일 뿐(값 없음은 뒤, 같으면 이름). */
export function sortItems(items: readonly FlowItem[], key: SortKey, axes: { long: number; short: number }): FlowItem[] {
  const v = (it: FlowItem): number | null => (key === 'mcap' ? it.mcap : (valueAt(it, key === 'long' ? axes.long : axes.short)?.vs ?? null));
  return [...items].sort((a, b) => {
    const va = v(a);
    const vb = v(b);
    if (va === null && vb === null) return a.name.localeCompare(b.name, 'ko');
    if (va === null) return 1;
    if (vb === null) return -1;
    return vb - va || a.name.localeCompare(b.name, 'ko');
  });
}

/** 그림에 올릴 항목 — 종목 단계에서 너무 많으면 시총 큰 순 `limit` 개(나머지는 순위 목록에만). */
export function drawable(view: LevelView, limit: number): { shown: FlowItem[]; hidden: number } {
  if (view.level !== 'FIELD' || view.items.length <= limit) return { shown: view.items, hidden: 0 };
  const byCap = [...view.items].sort((a, b) => (b.mcap ?? -1) - (a.mcap ?? -1) || a.id.localeCompare(b.id));
  return { shown: byCap.slice(0, limit), hidden: view.items.length - limit };
}

/** 사분면 개수 + 긴 창 기준 가장 강한·약한 항목(서버 값 정렬). */
export function summarize(view: LevelView, axes: { long: number; short: number }) {
  const counts: Record<Quadrant, number> = { LEAD: 0, WEAK: 0, LAG: 0, IMPR: 0 };
  let unknown = 0;
  for (const it of view.items) {
    const { x, y } = coords(it, axes);
    const q = quadrantOf(x, y);
    if (q) counts[q] += 1;
    else unknown += 1;
  }
  const ranked = sortItems(view.items, 'long', axes).filter((it) => valueAt(it, axes.long)?.vs !== null && valueAt(it, axes.long)?.vs !== undefined);
  return {
    counts,
    unknown,
    best: ranked[0] ?? null,
    worst: ranked.length > 1 ? ranked[ranked.length - 1] : null,
  };
}

/** 수익 분해 한 줄 — 값은 서버 조각 그대로. */
export interface DecompRow {
  label: string;
  value: number | null;
  unit: '%' | '%p';
  blank: string | null;
}

/**
 * 수익 분해 — 시장 수익률 + 섹터 vs 시장 + 분야 vs 섹터 + 종목 vs 분야(서버 조각). 합계 = 대상 자신의 수익률(서버 값) —
 * 화면이 더하지 않는다(서버가 반올림 전 값으로 뺀 차라 조각 합과 소수 셋째 자리에서 다를 수 있다).
 */
export function decomposition(
  doc: SectorGraphData,
  target: { sector: string | null; field: number | null; row: number | null },
  window: number,
): { rows: DecompRow[]; total: { label: string; value: number | null; blank: string | null } } {
  const rows: DecompRow[] = [];
  const m = doc.windows.find((w) => w.window === window) ?? null;
  rows.push({ label: `${MARKET_WORD[doc.market]} 시장(${doc.benchmark?.instrument_id ?? doc.benchmark?.name ?? '기준 종목'})`, value: m?.market_return_pct ?? null, unit: '%', blank: m?.blank_reason ?? null });
  let total: { label: string; value: number | null; blank: string | null } = { label: `${MARKET_WORD[doc.market]} 시장`, value: m?.market_return_pct ?? null, blank: m?.blank_reason ?? null };
  const sector = target.sector !== null ? (doc.sectors.find((s) => s.id === target.sector) ?? null) : null;
  if (sector) {
    const g = groupWindow(sector.rs, window, 'vs_market_pct');
    rows.push({ label: '섹터 초과', value: g.vs, unit: '%p', blank: g.blank });
    total = { label: sector.name, value: g.ret, blank: g.blank };
  }
  const field = target.field !== null ? (doc.fields[target.field] ?? null) : null;
  if (field) {
    const g = groupWindow(field.rs, window, 'vs_sector_pct');
    rows.push({ label: '분야 초과', value: g.vs, unit: '%p', blank: g.blank });
    total = { label: field.name, value: g.ret, blank: g.blank };
  }
  const row = target.row !== null ? (doc.rows[target.row] ?? null) : null;
  if (row) {
    const v = rowWindow(doc, row, window);
    rows.push({ label: '종목 고유', value: v.vs, unit: '%p', blank: v.blank });
    total = { label: row.name, value: v.ret, blank: v.blank };
  }
  return { rows, total };
}

/** 여러 섹터에 걸친 종목 한 줄 — 자기 분야의 섹터 + 섹터 ETF 편입으로 걸친 섹터(서버 `spans`). */
export interface BridgeRow {
  row: number;
  code: string;
  name: string;
  mcap: number | null;
  /** 자기 분야의 섹터 id(없으면 null). */
  home: string | null;
  field: number;
  spans: string[];
}

/** 지금 단계 범위에서 걸친 종목 — 시장 = 전부 · 섹터 = 그 섹터가 자기 섹터이거나 걸친 섹터 · 분야 = 그 분야. 걸친 섹터 많은 순 → 시총 순. */
export function bridgeRows(doc: SectorGraphData, path: FlowPath): BridgeRow[] {
  const out: BridgeRow[] = [];
  doc.rows.forEach((r, i) => {
    const spans = r.spans ?? [];
    if (!spans.length) return;
    const home = doc.fields[r.field]?.sector ?? null;
    if (path.field !== null) {
      if (r.field !== path.field) return;
    } else if (path.sector !== null) {
      if (home !== path.sector && !spans.includes(path.sector)) return;
    }
    out.push({ row: i, code: r.code, name: r.name, mcap: r.mcap, home, field: r.field, spans });
  });
  return out.sort((a, b) => b.spans.length - a.spans.length || (b.mcap ?? -1) - (a.mcap ?? -1) || a.code.localeCompare(b.code));
}

/** 관계 보기 가운데 후보 — 지금 단계 범위의 시총 큰 종목(값의 순서). */
export function centerCandidates(doc: SectorGraphData, path: FlowPath, limit = 10): number[] {
  const idx: number[] = [];
  doc.rows.forEach((r, i) => {
    if (path.field !== null && r.field !== path.field) return;
    if (path.field === null && path.sector !== null && doc.fields[r.field]?.sector !== path.sector) return;
    idx.push(i);
  });
  return idx.sort((a, b) => (doc.rows[b].mcap ?? -1) - (doc.rows[a].mcap ?? -1) || doc.rows[a].code.localeCompare(doc.rows[b].code)).slice(0, limit);
}

export interface SupplyLink {
  /** 상대 종목 행(이 지도에 있으면). */
  row: number | null;
  other: { market: AtlasMarket; code: string; name: string | null };
  /** 상대가 가운데 기업의 공급사인가 · 고객인가. */
  side: 'supplier' | 'customer';
  /** 누가 밝혔나 — 가운데 기업 · 상대 · 둘 다(서버 `disclosed_by` 를 가운데 기준으로 읽음). */
  disclosedBy: 'center' | 'other' | 'both';
  provenance: string | null;
  quality: string | null;
  period: string | null;
  basis: string | null;
}

export interface Relations {
  center: number;
  /** 같은 분야 종목(시총 큰 순, 자기 제외). */
  peers: number[];
  peersTotal: number;
  /** 같은 발행사·연계 자산(서버 선). */
  edges: { kind: GraphEdge['kind']; other: { market: AtlasMarket; code: string; name: string | null }; basis: string | null; evidence_url: string | null; review_state: string | null; row: number | null }[];
  /** 공급·고객(서버 선 — 미장 제3자 언어모델 추출). 상대마다 하나(두 쪽이 다 밝혔으면 `both`), 시총 큰 순. */
  supply: SupplyLink[];
}

export function relationsOf(doc: SectorGraphData, center: number, peerLimit = 8): Relations {
  const c = doc.rows[center];
  const same = doc.rows
    .map((r, i) => ({ r, i }))
    .filter(({ r, i }) => r.field === c.field && i !== center)
    .sort((a, b) => (b.r.mcap ?? -1) - (a.r.mcap ?? -1) || a.r.code.localeCompare(b.r.code));
  const byCode = new Map(doc.rows.map((r, i) => [r.code, i]));
  const touching = doc.edges.filter((e) => (e.a.market === doc.market && e.a.code === c.code) || (e.b.market === doc.market && e.b.code === c.code));
  const supplyMap = new Map<string, SupplyLink>();
  for (const e of touching) {
    if (e.kind !== 'SUPPLY_CHAIN' && e.kind !== 'CUSTOMER') continue;
    // a = 파는 쪽, b = 사는 쪽. 가운데가 b 면 상대는 공급사, a 면 상대는 고객.
    const centerIsA = e.a.market === doc.market && e.a.code === c.code;
    const other = centerIsA ? e.b : e.a;
    const side: SupplyLink['side'] = centerIsA ? 'customer' : 'supplier';
    const by: SupplyLink['disclosedBy'] = e.disclosed_by === null ? 'other' : (e.disclosed_by === 'a') === centerIsA ? 'center' : 'other';
    const key = `${side}|${other.market}:${other.code}`;
    const held = supplyMap.get(key);
    if (held) {
      if (held.disclosedBy !== by) held.disclosedBy = 'both';
      continue;
    }
    supplyMap.set(key, {
      row: other.market === doc.market ? (byCode.get(other.code) ?? null) : null,
      other,
      side,
      disclosedBy: by,
      provenance: e.provenance,
      quality: e.quality,
      period: e.period,
      basis: e.basis,
    });
  }
  const supply = [...supplyMap.values()].sort((x, y) => (y.row !== null ? (doc.rows[y.row].mcap ?? -1) : -1) - (x.row !== null ? (doc.rows[x.row].mcap ?? -1) : -1) || x.other.code.localeCompare(y.other.code));
  const edges = touching
    .filter((e) => e.kind === 'SAME_ISSUER' || e.kind === 'LINKED')
    .map((e) => {
      const other = e.a.market === doc.market && e.a.code === c.code ? e.b : e.a;
      return {
        kind: e.kind,
        other,
        basis: e.basis,
        evidence_url: e.evidence_url,
        review_state: e.review_state,
        row: other.market === doc.market ? (byCode.get(other.code) ?? null) : null,
      };
    });
  return { center, peers: same.slice(0, peerLimit).map((x) => x.i), peersTotal: same.length, edges, supply };
}

/** 공급·고객처럼 생산자가 없는 관계선 — 서버 `edge_kinds` 의 상태·사유 그대로. */
export function missingKinds(doc: SectorGraphData, kinds: readonly string[]): { kind: string; label: string; reason: string }[] {
  return doc.edge_kinds
    .filter((k) => kinds.includes(k.kind))
    .map((k) => {
      const m = k.markets.find((x) => x.market === doc.market) ?? null;
      if (m && m.status === 'OK') return null;
      return { kind: k.kind, label: k.label, reason: m?.blank_reason ?? `${k.label} — ${m?.status ?? '상태 없음'}` };
    })
    .filter((x): x is { kind: string; label: string; reason: string } => x !== null);
}

/** 검색 — 이름·코드에 글자가 든 종목 행(서버 순서, 최대 `limit`). */
export function findRows(doc: SectorGraphData, query: string, limit = 12): number[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const out: number[] = [];
  for (let i = 0; i < doc.rows.length && out.length < limit; i++) {
    const r = doc.rows[i];
    if (r.code.toLowerCase().includes(q) || r.name.toLowerCase().includes(q)) out.push(i);
  }
  return out;
}

/** 종목 행 → 그 종목이 든 단계(섹터·분야). */
export function pathOfRow(doc: SectorGraphData, row: number): FlowPath {
  const r = doc.rows[row];
  return { sector: doc.fields[r.field]?.sector ?? null, field: r.field };
}

/**
 * 다른 화면이 이름으로 보낸 자리(브리핑 섹터 막대 이름) — 서버 분야·섹터 이름과 **글자가 같을 때만** 그 단계를 연다.
 * 이름을 짐작해 잇지 않는다(같은 이름이 없으면 null — 호출자가 "같은 이름 없음"을 적고 시장 단계로 연다).
 */
export function pathOfName(doc: SectorGraphData, name: string): FlowPath | null {
  const n = name.trim();
  if (!n) return null;
  const fi = doc.fields.findIndex((f) => f.name === n);
  if (fi >= 0) return { sector: doc.fields[fi].sector, field: fi };
  const s = doc.sectors.find((x) => x.name === n);
  if (s) return { sector: s.id, field: null };
  return null;
}

/** 경로가 이 문서에서 유효한지(시장을 바꾸면 분야 번호가 달라진다). */
export function validPath(doc: SectorGraphData, path: FlowPath): FlowPath {
  if (path.field !== null) {
    const f = doc.fields[path.field];
    if (!f) return ROOT;
    return { sector: f.sector, field: path.field };
  }
  if (path.sector !== null && !doc.sectors.some((s) => s.id === path.sector)) return ROOT;
  return path;
}
