/** 시장 지도 트리맵(DESK-1018 §3.2) — 칸 넓이 합 = 부모 넓이, 칸 겹침 0, 값 없음은 0 이 아님, 서버 값 그대로 색 값. */
import { describe, expect, it } from 'vitest';
import type { SectorGraphData } from '../../../data/atlas';
import type { AtlasIntradayData } from '../../../data/atlasIntraday';
import { bucketOf, buckets, colorOf, HEAD, hit, intensity, layoutMarket, SECTOR_GAP, sectorChange, sectorHead, sectorShare, squarify, type Rect } from './treemap';

const area = (r: Rect) => r.w * r.h;
const overlap = (a: Rect, b: Rect) => Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)) * Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));

describe('squarify', () => {
  it('넓이는 값에 비례, 합 = 부모, 서로 겹치지 않음, 모두 부모 안', () => {
    const parent = { x: 0, y: 0, w: 600, h: 400 };
    const values = [500, 300, 200, 120, 80, 50, 30, 10, 5, 5];
    const rects = squarify(values, parent);
    const total = values.reduce((a, b) => a + b, 0);
    rects.forEach((r, i) => expect(area(r)).toBeCloseTo((values[i] / total) * area(parent), 6));
    expect(rects.reduce((a, r) => a + area(r), 0)).toBeCloseTo(area(parent), 6);
    for (let i = 0; i < rects.length; i += 1) {
      const r = rects[i];
      expect(r.x).toBeGreaterThanOrEqual(-1e-9);
      expect(r.y).toBeGreaterThanOrEqual(-1e-9);
      expect(r.x + r.w).toBeLessThanOrEqual(600 + 1e-6);
      expect(r.y + r.h).toBeLessThanOrEqual(400 + 1e-6);
      for (let j = i + 1; j < rects.length; j += 1) expect(overlap(r, rects[j])).toBeLessThan(1e-6);
    }
  });

  it('빈 값·0 합·빈 칸은 빈 결과', () => {
    expect(squarify([], { x: 0, y: 0, w: 10, h: 10 })).toEqual([]);
    expect(squarify([0, 0], { x: 0, y: 0, w: 10, h: 10 })).toEqual([]);
    expect(squarify([1], { x: 0, y: 0, w: 0, h: 10 })).toEqual([]);
  });
});

/** 두 섹터 · 세 분야 · 다섯 종목(하나는 시총 없음). */
function doc(): SectorGraphData {
  const row = (code: string, field: number, mcap: number | null, r20: number | null, w5: number | null) => ({
    code, name: `종목${code}`, field, mcap, x: 0, y: 0, r: 1, w_field_bp: null, w_sector_bp: null, share_of_parent_bp: null,
    ret: [r20, null], vs_field: [null, null], vs_sector: [null, null], pct: [null, null], marks: null, w52: null, spans: null, logo: false,
    why: r20 === null ? [0, null] : null,
    w5: { ret: w5, vs_field: null, vs_sector: null, pct: null, mark: 0, why: null },
  });
  return {
    sectors: [{ id: 'IT', name: '정보기술' }, { id: 'FIN', name: '금융' }],
    fields: [{ id: 'semi', name: '반도체', sector: 'IT' }, { id: 'sw', name: '소프트웨어', sector: 'IT' }, { id: 'bank', name: '은행', sector: 'FIN' }],
    rows: [row('005930', 0, 4000, 2.5, 1.2), row('000660', 0, 1500, -1.0, null), row('035420', 1, 300, 0.4, 0.1), row('105560', 2, 250, null, -0.3), row('999999', 2, null, 1, 1)],
    reasons: ['기준일 봉 없음'],
  } as unknown as SectorGraphData;
}

describe('layoutMarket', () => {
  const rect = { x: 0, y: 0, w: 800, h: 500 };
  const base = { size: 'mcap' as const, color: 'w20' as const, turnover: new Map(), today: new Map(), todayWhy: '장중 스윕 없음', focus: null };

  it('시총 없는 종목은 넓이 보기에서 빠지고 빠진 수를 센다 · 섹터는 넓이 합 큰 순', () => {
    const l = layoutMarket(doc(), rect, base);
    expect(l.left_out).toBe(1);
    expect(l.cells.filter((c) => c.kind === 'sector').map((c) => c.id)).toEqual(['IT', 'FIN']);
    expect(l.cells.filter((c) => c.kind === 'stock').map((c) => c.id)).toEqual(['005930', '000660', '035420', '105560']);
    // 종목 칸끼리 겹치지 않는다.
    const stocks = l.cells.filter((c) => c.kind === 'stock');
    for (let i = 0; i < stocks.length; i += 1) for (let j = i + 1; j < stocks.length; j += 1) expect(overlap(stocks[i].rect, stocks[j].rect)).toBeLessThan(1e-6);
  });

  it('값이 없으면 null + 서버 사유(0 으로 칠하지 않음) · 오늘 보기는 스윕 값', () => {
    const l = layoutMarket(doc(), rect, base);
    const kb = l.cells.find((c) => c.id === '105560')!;
    expect(kb.value).toBeNull();
    expect(kb.why).toBe('기준일 봉 없음');
    const today = new Map([['005930', 1.25]]);
    const t = layoutMarket(doc(), rect, { ...base, color: 'today', today });
    expect(t.cells.find((c) => c.id === '005930')!.value).toBe(1.25);
    expect(t.cells.find((c) => c.id === '000660')!.why).toBe('장중 스윕 없음');
  });

  it('섹터 하나에 맞추면 그 섹터만 · 같은 크기 보기는 시총 없는 종목도 넣는다', () => {
    expect(layoutMarket(doc(), rect, { ...base, focus: 'FIN' }).cells.filter((c) => c.kind === 'sector').map((c) => c.id)).toEqual(['FIN']);
    expect(layoutMarket(doc(), rect, { ...base, size: 'equal' }).left_out).toBe(0);
  });

  it('5세션 값 · 칸 찾기 · 세기 · 범례 구간', () => {
    const d = doc();
    expect(colorOf(d, 0, 'w5', new Map(), '').value).toBe(1.2);
    const l = layoutMarket(d, rect, base);
    const c = l.cells.find((x) => x.id === '005930')!;
    expect(hit(l.cells, c.rect.x + 1, c.rect.y + 1)?.id).toBe('005930');
    expect(intensity(6)).toBe(1);
    expect(intensity(null)).toBeNull();
    expect(bucketOf(-0.5)).toBe('flat');
    expect(bucketOf(7)).toBe('up3');
    expect(bucketOf(null)).toBeNull();
  });
});

describe('섹터 구분(TERDIEN 10-19 — 미장 섹터 구분)', () => {
  const rect = { x: 0, y: 0, w: 800, h: 500 };
  const base = { size: 'mcap' as const, color: 'w20' as const, turnover: new Map(), today: new Map(), todayWhy: '', focus: null };

  it('섹터 칸 사이에 바탕 틈이 있고, 종목 칸은 모두 자기 섹터 머리 띠 아래 안쪽에 놓인다', () => {
    const l = layoutMarket(doc(), rect, base);
    const sectors = l.cells.filter((c) => c.kind === 'sector');
    for (let i = 0; i < sectors.length; i += 1)
      for (let j = i + 1; j < sectors.length; j += 1) {
        const a = sectors[i].rect;
        const b = sectors[j].rect;
        const gapX = Math.max(b.x - (a.x + a.w), a.x - (b.x + b.w));
        const gapY = Math.max(b.y - (a.y + a.h), a.y - (b.y + b.h));
        expect(Math.max(gapX, gapY)).toBeGreaterThanOrEqual(2 * SECTOR_GAP - 1e-6);
      }
    for (const s of l.cells.filter((c) => c.kind === 'stock')) {
      const sec = sectors.find((x) => x.id === s.sector)!.rect;
      expect(s.rect.x).toBeGreaterThanOrEqual(sec.x);
      expect(s.rect.y).toBeGreaterThanOrEqual(sec.y + sectorHead(sec) - 1e-6);
      expect(s.rect.x + s.rect.w).toBeLessThanOrEqual(sec.x + sec.w + 1e-6);
      expect(s.rect.y + s.rect.h).toBeLessThanOrEqual(sec.y + sec.h + 1e-6);
    }
    expect(sectorHead(sectors[0].rect)).toBe(HEAD);
  });

  it('섹터 머리 값 = 서버 값 그대로(오늘 = 스윕 섹터 change_pct · 5/20 = rs return_pct) · 없으면 사유', () => {
    const d = {
      ...doc(),
      sectors: [
        { id: 'IT', name: '정보기술', share_of_parent_bp: 5843, share_blank_reason: null, rs: [{ window: 5, return_pct: -5.88, blank_reason: null }, { window: 20, return_pct: null, blank_reason: '기준일 봉 없음' }] },
        { id: 'FIN', name: '금융', share_of_parent_bp: null, share_blank_reason: '시총 모름', rs: [] },
      ],
    } as unknown as SectorGraphData;
    expect(sectorChange(d, 'IT', 'w5', null)).toEqual({ value: -5.88, why: null });
    expect(sectorChange(d, 'IT', 'w20', null)).toEqual({ value: null, why: '기준일 봉 없음' });
    expect(sectorChange(d, 'FIN', 'w5', null).value).toBeNull();
    const intra = { blank_reason: '스윕 행 없음', sectors: [{ id: 'IT', change_pct: 1.07, blank_reason: null }, { id: 'FIN', change_pct: null, blank_reason: null }] } as unknown as AtlasIntradayData;
    expect(sectorChange(d, 'IT', 'today', intra)).toEqual({ value: 1.07, why: null });
    expect(sectorChange(d, 'FIN', 'today', intra)).toEqual({ value: null, why: '스윕 행 없음' });
    expect(sectorShare(d, 'IT').value).toBeCloseTo(58.43, 6);
    expect(sectorShare(d, 'FIN')).toEqual({ value: null, why: '시총 모름' });
  });

  it('범례 구간은 보기별 포화 폭(cap)의 ⅓·1 경계', () => {
    expect(bucketOf(2, 8)).toBe('flat');
    expect(bucketOf(5, 8)).toBe('up1');
    expect(bucketOf(-9, 8)).toBe('dn3');
    expect(buckets(15).map((b) => b.id)).toEqual(['dn3', 'dn1', 'flat', 'up1', 'up3']);
  });
});
