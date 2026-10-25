/**
 * 브리핑 시장 지도 칸 — 겹침 0 · 칸이 지도 안 · 넓이 = 종목 수 비례 · 작은 칸은 글자 없음 · 종목 0 분야는 빠지고 세어짐.
 */
import { describe, expect, it } from 'vitest';
import type { IntradayField, IntradaySector } from '../../data/atlasIntraday';
import { LABEL_H, LABEL_W, layoutBriefMap, overlaps, tileAlpha } from './mapLayout';

const sector = (id: string): IntradaySector => ({
  id,
  name: `섹터${id}`,
  change_pct: 0,
  coverage_bp: 10000,
  source: { kind: 'FIELDS', fund: null },
  fields: 0,
  fields_priced: 0,
  adv: null,
  dec: null,
  limit_up: null,
  limit_down: null,
  tail: null,
  blank_reason: null,
});

let n = 0;
const field = (s: string, members: number, change: number | null = 1): IntradayField => ({
  id: `f${n++}`,
  name: `분야${n}`,
  sector: { id: s, name: `섹터${s}` },
  source: 'CONSTITUENTS',
  change_pct: change,
  coverage_bp: 10000,
  members,
  priced: members,
  adv: null,
  dec: null,
  limit_up: null,
  limit_down: null,
  codes: [],
  movers: { up: [], down: [] },
  blank_reason: null,
});

describe('layoutBriefMap', () => {
  // 실데이터 모양(국장 섹터 11 · 분야 26, 종목 수 2–401)을 흉내 — 큰 분야와 아주 작은 분야가 섞인다.
  const sizes = [401, 247, 217, 199, 186, 178, 166, 141, 138, 108, 95, 68, 65, 50, 39, 30, 29, 28, 25, 15, 13, 10, 8, 5, 3, 2];
  const sectors = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k'].map(sector);
  const fields = sizes.map((m, i) => field(sectors[i % sectors.length].id, m));
  const rect = { x: 0, y: 0, w: 900, h: 380 };
  const out = layoutBriefMap(sectors, [...fields, field('a', 0)], rect);
  const tiles = out.blocks.flatMap((b) => b.tiles);

  it('모든 분야가 칸을 받고(종목 0 분야는 빠져 세어짐) 칸끼리 겹치지 않는다', () => {
    expect(tiles).toHaveLength(sizes.length);
    expect(out.left_out).toBe(1);
    for (let i = 0; i < tiles.length; i++) for (let j = i + 1; j < tiles.length; j++) expect(overlaps(tiles[i].rect, tiles[j].rect)).toBe(false);
  });

  it('칸은 지도 안에 있고 섹터 머리 띠와도 겹치지 않는다', () => {
    for (const t of tiles) {
      expect(t.rect.x).toBeGreaterThanOrEqual(-0.01);
      expect(t.rect.y).toBeGreaterThanOrEqual(-0.01);
      expect(t.rect.x + t.rect.w).toBeLessThanOrEqual(rect.w + 0.01);
      expect(t.rect.y + t.rect.h).toBeLessThanOrEqual(rect.h + 0.01);
    }
    for (const b of out.blocks.filter((x) => x.head)) {
      const headRect = { x: b.rect.x, y: b.rect.y, w: b.rect.w, h: 18 };
      for (const t of tiles) expect(overlaps(headRect, t.rect)).toBe(false);
    }
  });

  it('작은 칸은 글자 없음, 큰 칸만 이름 + 등락', () => {
    for (const t of tiles) {
      if (t.label === 'full') expect(t.rect.w >= LABEL_W && t.rect.h >= LABEL_H).toBe(true);
    }
    expect(tiles.some((t) => t.label === 'none')).toBe(true);
    expect(tiles.find((t) => t.field.members === 401)?.label).toBe('full');
  });

  it('색 세기 — 값 없음 = null(회색), ±3% 에서 포화', () => {
    expect(tileAlpha(null)).toBeNull();
    expect(tileAlpha(3)).toBeCloseTo(0.92);
    expect(tileAlpha(-9)).toBeCloseTo(0.92);
    expect(tileAlpha(0)).toBeCloseTo(0.12);
  });
});
