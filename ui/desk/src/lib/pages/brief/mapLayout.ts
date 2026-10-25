/**
 * 브리핑 시장 지도 칸 나누기(2026-10-25 정민님 "시장지도는 너무 겹쳐서 깨진다" — 승인 시안 BriefPC 띠 4). 섹터 → 분야 squarified 트리맵
 * (지도 탭과 같은 `squarify` — Bruls·Huizing·van Wijk 2000), 절대 좌표라 칸이 겹치지 않는다. 칸 넓이 = 분야 종목 수(서버 `members`),
 * 색 값 = 분야 등락(서버 `change_pct`). 화면은 기하만 계산하고 값은 고르지 않는다. 종목이 0 인 분야는 넓이가 없어 빠지고 그 수를 센다.
 * 작은 칸은 글자를 싣지 않는다(`label` = 없음) — 이름 · 등락은 툴팁과 누름(아래 한 줄).
 */
import type { IntradayField, IntradaySector } from '../../data/atlasIntraday';
import { squarify, type Rect } from '../atlas/treemap/treemap';

/** 섹터 머리 띠 높이(px) — 이보다 낮은 섹터는 머리 없이 칸만. */
export const MAP_HEAD = 18;
/** 칸 사이 틈(px). */
export const MAP_GAP = 2;
/** 이름 · 등락 두 줄을 실을 수 있는 최소 칸(px). */
export const LABEL_W = 56;
export const LABEL_H = 36;
/** 이름 한 줄만 실을 수 있는 최소 칸(px). */
export const NAME_W = 44;
export const NAME_H = 20;

export interface MapTile {
  field: IntradayField;
  rect: Rect;
  /** 칸에 실을 글자 — 'full' = 이름 + 등락, 'name' = 이름만, 'none' = 글자 없음. */
  label: 'full' | 'name' | 'none';
}

export interface MapBlock {
  sector: IntradaySector;
  rect: Rect;
  /** 머리 띠를 그리는가(섹터 칸이 충분히 클 때). */
  head: boolean;
  tiles: MapTile[];
}

export interface MapLayout {
  blocks: MapBlock[];
  /** 종목 수가 0 이라 넓이가 없어 빠진 분야 수. */
  left_out: number;
}

export function labelFor(r: Rect): MapTile['label'] {
  if (r.w >= LABEL_W && r.h >= LABEL_H) return 'full';
  if (r.w >= NAME_W && r.h >= NAME_H) return 'name';
  return 'none';
}

/** 섹터(종목 수 합 큰 순) → 분야(종목 수 큰 순) 칸. 섹터 순서가 같으면 이름 순. */
export function layoutBriefMap(sectors: readonly IntradaySector[], fields: readonly IntradayField[], rect: Rect): MapLayout {
  let leftOut = 0;
  const bySector = new Map<string, IntradayField[]>();
  for (const f of fields) {
    if (f.sector === null) {
      leftOut += 1;
      continue;
    }
    if (f.members <= 0) {
      leftOut += 1;
      continue;
    }
    const list = bySector.get(f.sector.id) ?? [];
    list.push(f);
    bySector.set(f.sector.id, list);
  }
  const groups = sectors
    .map((s) => {
      const fs = [...(bySector.get(s.id) ?? [])].sort((a, b) => b.members - a.members || a.name.localeCompare(b.name));
      return { sector: s, fields: fs, total: fs.reduce((n, f) => n + f.members, 0) };
    })
    .filter((g) => g.total > 0)
    .sort((a, b) => b.total - a.total || a.sector.name.localeCompare(b.sector.name));
  const outer = squarify(
    groups.map((g) => g.total),
    rect,
  );
  const blocks: MapBlock[] = groups.map((g, i) => {
    const o = outer[i];
    const sr: Rect = { x: o.x, y: o.y, w: Math.max(0, o.w - MAP_GAP), h: Math.max(0, o.h - MAP_GAP) };
    const head = sr.h >= MAP_HEAD + NAME_H && sr.w >= NAME_W;
    const inner: Rect = head ? { x: sr.x, y: sr.y + MAP_HEAD, w: sr.w, h: sr.h - MAP_HEAD } : sr;
    const rects = squarify(
      g.fields.map((f) => f.members),
      inner,
    );
    const tiles = g.fields.map((f, j) => {
      const r = rects[j];
      const t: Rect = { x: r.x, y: r.y, w: Math.max(0, r.w - 1), h: Math.max(0, r.h - 1) };
      return { field: f, rect: t, label: labelFor(t) };
    });
    return { sector: g.sector, rect: sr, head, tiles };
  });
  return { blocks, left_out: leftOut };
}

/** 두 칸이 겹치는가(시험용 — 넓이 > 0.01px² 인 교차). */
export function overlaps(a: Rect, b: Rect): boolean {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
  return w > 0.1 && h > 0.1;
}

/** 칸 색 세기(0…1) — ±3% 에서 포화. 값이 없으면 null(회색). */
export function tileAlpha(v: number | null, cap = 3): number | null {
  if (v === null || !Number.isFinite(v)) return null;
  return 0.12 + 0.8 * Math.min(1, Math.abs(v) / cap);
}
