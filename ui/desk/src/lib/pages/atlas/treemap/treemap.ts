/**
 * 시장 지도 트리맵(DESK-1018 §3.2) — 섹터 → 분야 → 종목 칸 나누기와 칸 색 값 고르기. 순수 함수.
 * 칸 넓이·색 값은 서버 값 그대로(시총 = `ui.sector_graph.v1` rows.mcap, 오늘 = `ui.atlas_intraday.v1` stocks.change_bp,
 * 거래대금 = 같은 stocks.turnover, 5·20세션 = rows 의 ret) — 화면은 기하(squarified, Bruls·Huizing·van Wijk 2000)만 계산한다.
 * 값이 없는 칸은 0 이 아니라 '값 없음'(회색 + 사유)이고, 넓이 값이 없는 종목은 그 넓이 보기에서 빠지며 빠진 수를 센다.
 */
import type { GraphRow, SectorGraphData } from '../../../data/atlas';
import type { AtlasIntradayData } from '../../../data/atlasIntraday';

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type SizeBy = 'mcap' | 'turnover' | 'equal';
export type ColorBy = 'today' | 'w5' | 'w20';

/** 칸 하나 — 섹터 머리·분야 머리·종목. */
export interface Cell {
  kind: 'sector' | 'field' | 'stock';
  /** 섹터 id · 분야 id · 종목 코드. */
  id: string;
  name: string;
  rect: Rect;
  /** 종목: rows 번호. */
  row?: number;
  /** 종목: 색 값(%) 또는 null. */
  value?: number | null;
  /** 종목: 값이 없을 때 사유. */
  why?: string | null;
  /** 종목·분야: 속한 섹터 id. */
  sector: string;
}

export interface Layout {
  cells: Cell[];
  /** 넓이 값이 없어 그 넓이 보기에서 빠진 종목 수. */
  left_out: number;
}

/** 섹터 머리 띠 높이(px) — 이름 · 등락 · 비중, 머리 아래에 자식 칸. 분야는 머리 없이 틈으로만 묶는다. */
export const HEAD = 20;
/** 칸 사이 틈(px). */
export const GAP = 1;
/** 섹터 바깥 틈(px) — 섹터 테두리(굵은 경계)가 바탕 위로 드러나는 폭. */
export const SECTOR_GAP = 2;
/** 머리 띠를 그릴 수 있는 섹터 최소 높이·폭(px) — 그보다 작으면 머리 없이 테두리만. */
export const HEAD_MIN_H = HEAD + 14;
export const HEAD_MIN_W = 36;

function worst(row: number[], side: number, scale: number): number {
  let max = -Infinity;
  let min = Infinity;
  let sum = 0;
  for (const v of row) {
    const a = v * scale;
    sum += a;
    if (a > max) max = a;
    if (a < min) min = a;
  }
  const s2 = side * side;
  const sum2 = sum * sum;
  return Math.max((s2 * max) / sum2, sum2 / (s2 * min));
}

/**
 * squarified 트리맵 — `values`(양수, 큰 순 정렬된 것을 권장) 를 `rect` 안에 넓이 비례 칸으로. 반환 순서 = 입력 순서.
 * 값 합이 0 이거나 칸이 없으면 빈 배열.
 */
export function squarify(values: readonly number[], rect: Rect): Rect[] {
  const total = values.reduce((a, b) => a + b, 0);
  const out: Rect[] = new Array(values.length);
  if (values.length === 0 || total <= 0 || rect.w <= 0 || rect.h <= 0) return [];
  const scale = (rect.w * rect.h) / total;
  let free = { ...rect };
  let i = 0;
  while (i < values.length) {
    const side = Math.min(free.w, free.h);
    const row: number[] = [values[i]];
    let j = i + 1;
    while (j < values.length && worst([...row, values[j]], side, scale) <= worst(row, side, scale)) {
      row.push(values[j]);
      j += 1;
    }
    const area = row.reduce((a, b) => a + b, 0) * scale;
    const horizontal = free.w >= free.h; // 남은 칸이 넓으면 세로 줄을 왼쪽에 놓는다
    const thick = area / side;
    let offset = 0;
    for (let k = 0; k < row.length; k += 1) {
      const len = (row[k] * scale) / thick;
      out[i + k] = horizontal
        ? { x: free.x, y: free.y + offset, w: thick, h: len }
        : { x: free.x + offset, y: free.y, w: len, h: thick };
      offset += len;
    }
    free = horizontal ? { x: free.x + thick, y: free.y, w: free.w - thick, h: free.h } : { x: free.x, y: free.y + thick, w: free.w, h: free.h - thick };
    i = j;
  }
  return out;
}

/** 섹터 칸의 머리 띠 높이 — 작은 섹터는 0(테두리만). */
export function sectorHead(r: Rect): number {
  return r.h >= HEAD_MIN_H && r.w >= HEAD_MIN_W ? HEAD : GAP;
}

function inset(r: Rect, head: number): Rect {
  return { x: r.x + GAP, y: r.y + head, w: Math.max(0, r.w - 2 * GAP), h: Math.max(0, r.h - head - GAP) };
}

/** 종목의 넓이 값 — 없으면 null(그 보기에서 빠짐). */
export function sizeOf(row: GraphRow, by: SizeBy, turnover: ReadonlyMap<string, number | null>): number | null {
  if (by === 'equal') return 1;
  if (by === 'mcap') return row.mcap !== null && row.mcap > 0 ? row.mcap : null;
  const t = turnover.get(row.code);
  return t !== null && t !== undefined && t > 0 ? t : null;
}

/** 오늘 등락(%) — 장중 스윕 값, 종목 코드로. */
export function todayOf(intraday: AtlasIntradayData | null): Map<string, number | null> {
  const m = new Map<string, number | null>();
  for (const s of intraday?.stocks ?? []) m.set(s.code, s.change_bp === null ? null : s.change_bp / 100);
  return m;
}

/** 칸 색 값(%)과 없을 때 사유 — 서버 값 그대로 고르기만 한다. */
export function colorOf(
  doc: SectorGraphData,
  i: number,
  by: ColorBy,
  today: ReadonlyMap<string, number | null>,
  todayWhy: string,
): { value: number | null; why: string | null } {
  const row = doc.rows[i];
  if (by === 'today') {
    const v = today.get(row.code);
    if (v === undefined) return { value: null, why: todayWhy };
    return v === null ? { value: null, why: '스윕 응답에 등락률 칸이 없음' } : { value: v, why: null };
  }
  if (by === 'w5') {
    if (!row.w5) return { value: null, why: '서버가 5세션 창을 싣지 않음' };
    const v = row.w5.ret;
    return v === null ? { value: null, why: row.w5.why === null ? '5세션 수익률 없음' : (doc.reasons[row.w5.why] ?? '5세션 수익률 없음') } : { value: v, why: null };
  }
  const v = row.ret[0];
  const w = row.why?.[0] ?? null;
  return v === null ? { value: null, why: w === null ? '20세션 수익률 없음' : (doc.reasons[w] ?? '20세션 수익률 없음') } : { value: v, why: null };
}

/**
 * 시장 → (섹터 → 분야 → 종목) 칸. `focus` = 섹터 하나만 그 칸 전체에. 섹터 순서 = 넓이 합 큰 순(같으면 이름 순).
 * 분야의 섹터가 없으면 그 분야는 '분류 없음' 섹터로 모은다(빼지 않는다).
 */
export function layoutMarket(
  doc: SectorGraphData,
  rect: Rect,
  opts: { size: SizeBy; color: ColorBy; turnover: ReadonlyMap<string, number | null>; today: ReadonlyMap<string, number | null>; todayWhy: string; focus: string | null },
): Layout {
  const UNSECTORED = '_';
  const sectorName = new Map(doc.sectors.map((s) => [s.id, s.name]));
  // 섹터 → 분야 → 종목(넓이 값 있는 것)
  const tree = new Map<string, Map<number, { row: number; size: number }[]>>();
  let leftOut = 0;
  doc.rows.forEach((row, i) => {
    const size = sizeOf(row, opts.size, opts.turnover);
    if (size === null) {
      leftOut += 1;
      return;
    }
    const field = doc.fields[row.field];
    const sector = field?.sector ?? UNSECTORED;
    if (opts.focus !== null && sector !== opts.focus) return;
    if (!tree.has(sector)) tree.set(sector, new Map());
    const fields = tree.get(sector)!;
    if (!fields.has(row.field)) fields.set(row.field, []);
    fields.get(row.field)!.push({ row: i, size });
  });
  const sum = (xs: { size: number }[]) => xs.reduce((a, b) => a + b.size, 0);
  const sectors = [...tree.entries()]
    .map(([id, fields]) => ({ id, fields, total: [...fields.values()].reduce((a, f) => a + sum(f), 0) }))
    .sort((a, b) => b.total - a.total || (sectorName.get(a.id) ?? a.id).localeCompare(sectorName.get(b.id) ?? b.id));
  const cells: Cell[] = [];
  const sectorRects = squarify(sectors.map((s) => s.total), rect);
  sectors.forEach((s, si) => {
    const outer = sectorRects[si];
    if (!outer) return;
    // 섹터 = 바탕 틈(SECTOR_GAP) 안의 테두리 칸 + 머리 띠 — 칸 색이 모두 회색(값 없음)이어도 섹터 경계가 보인다.
    const sr = { x: outer.x + SECTOR_GAP, y: outer.y + SECTOR_GAP, w: Math.max(0, outer.w - 2 * SECTOR_GAP), h: Math.max(0, outer.h - 2 * SECTOR_GAP) };
    cells.push({ kind: 'sector', id: s.id, name: s.id === UNSECTORED ? '분류 없음' : (sectorName.get(s.id) ?? s.id), rect: sr, sector: s.id });
    const fields = [...s.fields.entries()]
      .map(([fi, members]) => ({ fi, members: members.sort((a, b) => b.size - a.size || doc.rows[a.row].code.localeCompare(doc.rows[b.row].code)), total: sum(members) }))
      .sort((a, b) => b.total - a.total || a.fi - b.fi);
    const fieldRects = squarify(fields.map((f) => f.total), inset(sr, sectorHead(sr)));
    fields.forEach((f, fj) => {
      const fr = fieldRects[fj];
      if (!fr) return;
      const field = doc.fields[f.fi];
      cells.push({ kind: 'field', id: field?.id ?? String(f.fi), name: field?.name ?? '', rect: fr, sector: s.id });
      // 분야는 머리 없이 1px 틈으로만 묶는다(종목 칸 틈과 겹쳐 분야 사이가 조금 더 넓다) — 이름은 큰 종목 칸 안 보조 글.
      const stockRects = squarify(f.members.map((m) => m.size), { x: fr.x, y: fr.y, w: Math.max(0, fr.w - GAP), h: Math.max(0, fr.h - GAP) });
      f.members.forEach((m, mk) => {
        const r = stockRects[mk];
        if (!r) return;
        const c = colorOf(doc, m.row, opts.color, opts.today, opts.todayWhy);
        const row = doc.rows[m.row];
        cells.push({ kind: 'stock', id: row.code, name: row.name, rect: r, row: m.row, value: c.value, why: c.why, sector: s.id });
      });
    });
  });
  return { cells, left_out: leftOut };
}

/** 발산 색의 세기(−1 … 1) — ±`cap`% 에서 포화, 0 근처 무채색. 색 자체는 그리는 쪽이 토큰으로. */
export function intensity(value: number | null, cap = 3): number | null {
  if (value === null || !Number.isFinite(value)) return null;
  return Math.max(-1, Math.min(1, value / cap));
}

/** 색 보기별 포화 폭(±%) — 오늘 3 · 5세션 8 · 20세션 15(창이 길수록 등락 폭이 커서 같은 색 세기를 맞춘다, 시안 AtlasMap). */
export const CAP: Record<ColorBy, number> = { today: 3, w5: 8, w20: 15 };

/** 범례 구간 — 포화 폭(cap)의 ⅓·1 경계. 누르면 그 구간 칸을 숨긴다(TradingView 히트맵 범례 꼴). */
export const BUCKET_IDS = ['dn3', 'dn1', 'flat', 'up1', 'up3'] as const;

export function buckets(cap = 3): { id: (typeof BUCKET_IDS)[number]; lo: number; hi: number; mid: number }[] {
  const t = cap / 3;
  return [
    { id: 'dn3', lo: -Infinity, hi: -cap, mid: -cap },
    { id: 'dn1', lo: -cap, hi: -t, mid: -(cap + t) / 2 },
    { id: 'flat', lo: -t, hi: t, mid: 0 },
    { id: 'up1', lo: t, hi: cap, mid: (cap + t) / 2 },
    { id: 'up3', lo: cap, hi: Infinity, mid: cap },
  ];
}

/** 옛 이름(±1 · ±3%) — 오늘 보기 구간. */
export const BUCKETS = buckets(3);

export function bucketOf(value: number | null, cap = 3): string | null {
  if (value === null || !Number.isFinite(value)) return null;
  return buckets(cap).find((b) => value >= b.lo && value < b.hi)?.id ?? null;
}

/** 섹터 머리 등락(%) — 서버 값 그대로: 오늘 = 장중 스윕 섹터 `change_pct`, 5·20세션 = 섹터 `rs[window].return_pct`. 없으면 null + 사유. */
export function sectorChange(
  doc: SectorGraphData,
  sectorId: string,
  by: ColorBy,
  intraday: AtlasIntradayData | null,
): { value: number | null; why: string | null } {
  if (by === 'today') {
    if (intraday === null) return { value: null, why: '장중 스윕 값을 아직 받지 못함' };
    const s = intraday.sectors.find((x) => x.id === sectorId);
    if (!s) return { value: null, why: '스윕에 이 섹터 행이 없음' };
    return s.change_pct === null ? { value: null, why: s.blank_reason ?? intraday.blank_reason ?? '섹터 등락 없음' } : { value: s.change_pct, why: null };
  }
  const sector = doc.sectors.find((x) => x.id === sectorId);
  const w = by === 'w5' ? 5 : 20;
  const rs = sector?.rs.find((r) => r.window === w);
  if (!rs) return { value: null, why: `서버가 ${w}세션 섹터 수익률을 싣지 않음` };
  return rs.return_pct === null ? { value: null, why: rs.blank_reason ?? `${w}세션 섹터 수익률 없음` } : { value: rs.return_pct, why: null };
}

/** 섹터의 시장 안 비중(%) — 서버 `share_of_parent_bp` 그대로. */
export function sectorShare(doc: SectorGraphData, sectorId: string): { value: number | null; why: string | null } {
  const s = doc.sectors.find((x) => x.id === sectorId);
  if (!s) return { value: null, why: null };
  return s.share_of_parent_bp === null ? { value: null, why: s.share_blank_reason } : { value: s.share_of_parent_bp / 100, why: null };
}

/** 점이 든 가장 작은 칸(종목 → 분야 → 섹터 순). */
export function hit(cells: readonly Cell[], x: number, y: number): Cell | null {
  let best: Cell | null = null;
  for (const c of cells) {
    const r = c.rect;
    if (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) {
      if (!best || r.w * r.h < best.rect.w * best.rect.h) best = c;
    }
  }
  return best;
}
