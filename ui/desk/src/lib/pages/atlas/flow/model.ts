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
import type { RotationData, RotationGap } from '../../../data/atlasRotation';
import { pctText } from '../graph';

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
  /** 부모 대비 상대 추세 회전(§21.3, 서버 `ui.rs_rotation.v1` 의 그 자식) — 회전 보기에서만. */
  rot?: RotSeries | null;
  /** 분기 펀드 포지셔닝(plan/UI.md §26.4, 서버 `ui.nport_sector_flow.v1` 의 그 섹터) — 그 축의 시장 단계에서만. */
  fund?: FundSeries | null;
}

/**
 * 한 섹터의 분기 펀드 포지셔닝 — 서버 점 그대로를 축 단위로만 옮긴 것(분기 = 서버 `quarters` 순서, 오래된 순):
 * x = 직전 분기 대비 비중 변화(`share_change` 0–1 → %p), y = 가격 효과 뺀 순매수 ÷ 직전 분기 섹터 가치(`flow_pct` 0–1 → %),
 * 원 넓이 = 그 분기 섹터 보유 가치(달러). 값이 없는 분기는 null 과 그 까닭(사유 사전의 말).
 */
export interface FundSeries {
  x: (number | null)[];
  y: (number | null)[];
  value: (number | null)[];
  xWhy: (string | null)[];
  yWhy: (string | null)[];
}

/** 한 자식의 회전 시계열 — 서버 배열 그대로(축 = 공개 구간 세션, 오래된 순). */
export interface RotSeries {
  ratio: (number | null)[];
  momentum: (number | null)[];
  quadrant: (Quadrant | null)[];
  rel: (number | null)[];
  gaps: RotationGap[];
  /** 서버가 이 자식 전체를 비운 사유. */
  blank: string | null;
}

/**
 * 그림 축의 원천 — 창 보기(x = 긴 창·y = 짧은 창 부모 대비 %p) 또는 회전 보기(x = 상대 추세 − 100, y = 추세 변화 − 100,
 * `t` = 축 위 시점, 소수면 두 세션 사이를 잇는다 — 재생용 보간일 뿐 새 값이 아니다).
 */
export interface Axes {
  long: number;
  short: number;
  rot?: { t: number; dates: string[] } | null;
  /** 분기 펀드 포지셔닝 보기(§26.4) — `t` = 분기 위 자리(소수 = 재생 중 두 분기 사이), `quarters` = 서버 분기. */
  fund?: { t: number; quarters: string[] } | null;
}

/** 시점 t 의 값 — 정수면 그 세션 값, 소수면 앞뒤 두 세션이 다 있을 때만 그 사이(재생 그림용). */
export function seriesAt(s: readonly (number | null)[], t: number): number | null {
  if (!s.length) return null;
  const i = Math.max(0, Math.min(s.length - 1, t));
  const lo = Math.floor(i);
  const hi = Math.ceil(i);
  const a = s[lo] ?? null;
  if (lo === hi) return a;
  const b = s[hi] ?? null;
  if (a === null || b === null) return null;
  return a + (b - a) * (i - lo);
}

/** 서버 회전 문서를 단계 항목에 붙인다 — 열쇠가 같은 자식만(섹터 id · 분야 id → 분야 번호 · 종목 코드). 없는 항목은 rot = null. */
export function attachRotation(view: LevelView, doc: SectorGraphData, rot: RotationData): LevelView {
  const byKey = new Map<string, RotSeries>();
  for (const c of rot.children) {
    const series: RotSeries = { ratio: c.ratio, momentum: c.momentum, quadrant: c.quadrant, rel: c.rel, gaps: c.gaps, blank: c.blank_reason };
    if (c.kind === 'SECTOR') byKey.set(`S:${c.id}`, series);
    else if (c.kind === 'FIELD') {
      const i = doc.fields.findIndex((f) => f.id === c.id);
      if (i >= 0) byKey.set(`F:${i}`, series);
    } else byKey.set(`I:${c.code ?? c.id}`, series);
  }
  return { ...view, items: view.items.map((it) => ({ ...it, rot: byKey.get(it.key) ?? null })) };
}

/** 서버 섹터 흐름을 시장 단계(섹터) 항목에 붙인다 — 섹터 id(TECH …)가 같은 것만, 없는 섹터는 fund = null. */
export function attachFund(view: LevelView, series: ReadonlyMap<string, FundSeries>): LevelView {
  return { ...view, items: view.items.map((it) => ({ ...it, fund: it.kind === 'SECTOR' ? (series.get(it.id) ?? null) : null })) };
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

/** 그림 좌표 — 창 보기 = (긴 창, 짧은 창) 부모 대비 %p · 회전 보기 = (상대 추세 − 100, 추세 변화 − 100) 시점 t. 없으면 null. */
export function coords(item: FlowItem, axes: Axes): { x: number | null; y: number | null } {
  if (axes.fund) {
    if (!item.fund) return { x: null, y: null };
    return { x: seriesAt(item.fund.x, axes.fund.t), y: seriesAt(item.fund.y, axes.fund.t) };
  }
  if (axes.rot) {
    if (!item.rot || item.rot.blank !== null) return { x: null, y: null };
    const r = seriesAt(item.rot.ratio, axes.rot.t);
    const m = seriesAt(item.rot.momentum, axes.rot.t);
    return { x: r === null ? null : r - 100, y: m === null ? null : m - 100 };
  }
  return { x: valueAt(item, axes.long)?.vs ?? null, y: valueAt(item, axes.short)?.vs ?? null };
}

/** 사분면 — 회전 보기는 서버 코드(그 세션), 창 보기는 두 서버 값의 부호. */
export function quadrantAt(item: FlowItem, axes: Axes): Quadrant | null {
  if (axes.rot) return item.rot && item.rot.blank === null ? (item.rot.quadrant[Math.round(axes.rot.t)] ?? null) : null;
  const { x, y } = coords(item, axes);
  return quadrantOf(x, y);
}

/** 그 세션까지 같은 사분면에 머문 세션 수(서버 코드의 연속 길이를 셀 뿐) — 회전 보기만. */
export function streakAt(item: FlowItem, axes: Axes): number | null {
  if (axes.fund || !axes.rot || !item.rot || item.rot.blank !== null) return null;
  const q = item.rot.quadrant;
  const t = Math.round(axes.rot.t);
  const at = q[t] ?? null;
  if (at === null) return null;
  let n = 0;
  for (let i = t; i >= 0 && q[i] === at; i--) n++;
  return n;
}

/** 축 이름. */
export function axisWords(axes: Axes): { x: string; y: string } {
  if (axes.fund) return { x: '비중 변화', y: '가격 뺀 순매수' };
  return axes.rot ? { x: '상대 추세', y: '추세 변화' } : { x: `${axes.long}세션`, y: `${axes.short}세션` };
}

/** 좌표 값 글자 — 창 보기 %p · 회전 보기 100 기준 지수(둘째 자리). */
export function coordText(v: number | null, axes: Axes, which: 'x' | 'y' = 'x'): string | null {
  if (v === null) return null;
  if (axes.fund) return pctText(v, which === 'x' ? '%p' : '%');
  return axes.rot ? (100 + v).toFixed(2) : pctText(v, '%p');
}

/** 좌표 값이 없는 사유. */
export function coordBlank(item: FlowItem, axes: Axes, which: 'x' | 'y'): string | null {
  if (axes.fund) {
    if (!item.fund) return '분기 펀드 포지셔닝 표에 없는 섹터';
    const i = Math.round(axes.fund.t);
    const why = (which === 'x' ? item.fund.xWhy : item.fund.yWhy)[i] ?? null;
    return coords(item, axes)[which] === null ? (why ?? '그 분기 값 없음') : null;
  }
  if (axes.rot) {
    if (!item.rot) return '이 단계 회전 응답에 없는 항목(분야 → 종목은 시총 큰 순만 받음)';
    if (item.rot.blank !== null) return item.rot.blank;
    return coords(item, axes)[which] === null ? '그 세션 값 없음(빈 날 · 워밍업 · k 없음)' : null;
  }
  return valueAt(item, which === 'x' ? axes.long : axes.short)?.blank ?? null;
}

export type Quadrant = 'LEAD' | 'WEAK' | 'LAG' | 'IMPR';

/** 사분면 = 두 부모 대비 값의 부호 정의(0 은 강한 쪽). 값이 하나라도 없으면 null. */
export function quadrantOf(x: number | null, y: number | null): Quadrant | null {
  if (x === null || y === null || !Number.isFinite(x) || !Number.isFinite(y)) return null;
  if (x >= 0) return y >= 0 ? 'LEAD' : 'WEAK';
  return y >= 0 ? 'IMPR' : 'LAG';
}

export function quadrantWords(q: Quadrant, axes: Axes): { name: string; sub: string } {
  // 펀드 포지셔닝 — 두 서버 값의 부호를 말로 옮길 뿐(판정 이름 없음, §26.4).
  if (axes.fund) {
    switch (q) {
      case 'LEAD':
        return { name: '비중↑ 순매수', sub: '비중이 늘고 가격 뺀 순매수' };
      case 'WEAK':
        return { name: '비중↑ 순매도', sub: '비중은 늘었으나 가격 뺀 순매도' };
      case 'LAG':
        return { name: '비중↓ 순매도', sub: '비중이 줄고 가격 뺀 순매도' };
      case 'IMPR':
        return { name: '비중↓ 순매수', sub: '비중은 줄었으나 가격 뺀 순매수' };
    }
  }
  if (axes.rot) {
    switch (q) {
      case 'LEAD':
        return { name: '선도', sub: '부모보다 강하고 더 강해지는 중' };
      case 'WEAK':
        return { name: '약화', sub: '부모보다 강하나 힘이 빠지는 중' };
      case 'LAG':
        return { name: '침체', sub: '부모보다 약하고 더 약해지는 중' };
      case 'IMPR':
        return { name: '개선', sub: '부모보다 약하나 힘이 붙는 중' };
    }
  }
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
export function sortItems(items: readonly FlowItem[], key: SortKey, axes: Axes): FlowItem[] {
  const v = (it: FlowItem): number | null => (key === 'mcap' ? it.mcap : coords(it, axes)[key === 'long' ? 'x' : 'y']);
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
export function summarize(view: LevelView, axes: Axes) {
  const counts: Record<Quadrant, number> = { LEAD: 0, WEAK: 0, LAG: 0, IMPR: 0 };
  let unknown = 0;
  for (const it of view.items) {
    const q = quadrantAt(it, axes);
    if (q) counts[q] += 1;
    else unknown += 1;
  }
  const ranked = sortItems(view.items, 'long', axes).filter((it) => coords(it, axes).x !== null);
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
