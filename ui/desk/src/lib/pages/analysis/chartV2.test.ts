/**
 * 종목분석 v2 차트 순수 함수 — 가격축 알약 겹침 풀기 · 말풍선 자리 · 로트 체결 이름(사실만) · 그림 저장 형식 · 봉 찾기 · 남은 시간.
 */
import { describe, expect, it } from 'vitest';
import { countdownText, lotCallouts, overlaps, parseDrawings, placeCallouts, pointIndex, relaxPills, snapPrice } from './chartV2';

describe('가격축 알약', () => {
  it('겹치는 알약은 묶어서 원하는 자리 가운데로 밀고, 서로 겹치지 않는다', () => {
    const out = relaxPills([{ y: 100, h: 18 }, { y: 104, h: 18 }, { y: 300, h: 18 }], 0, 400);
    const sorted = out.sort((a, b) => a.top - b.top);
    for (let i = 1; i < sorted.length; i++) expect(sorted[i].top).toBeGreaterThanOrEqual(sorted[i - 1].top + sorted[i - 1].h);
    // 묶음 가운데 ≈ 두 알약이 원한 가운데(102, 알약 사이 2px 를 빼면 101).
    expect((sorted[0].top + sorted[1].top + sorted[1].h) / 2).toBeCloseTo(101, 0);
    expect(sorted[2].top).toBeCloseTo(290, 0);
  });

  it('칸 끝을 넘지 않는다', () => {
    const out = relaxPills([{ y: 2, h: 18 }, { y: 4, h: 18 }], 1, 200);
    expect(Math.min(...out.map((p) => p.top))).toBeGreaterThanOrEqual(1);
  });
});

describe('말풍선 자리', () => {
  it('봉 상자 · 서로와 겹치지 않는 자리, 같은 앵커 둘은 위아래로 쌓인다', () => {
    const bar = { x: 95, y: 80, w: 10, h: 40 };
    const placed = placeCallouts(
      [
        { key: 'a', ax: 100, ay: 80, w: 60, h: 22, side: 'up', priority: 1 },
        { key: 'b', ax: 100, ay: 80, w: 60, h: 22, side: 'up', priority: 2 },
      ],
      [bar],
      { w: 400, h: 300 },
    );
    expect(placed).toHaveLength(2);
    expect(overlaps(placed[0], placed[1])).toBe(false);
    for (const p of placed) expect(overlaps(p, bar)).toBe(false);
  });

  it('자리가 끝내 없으면 뺀다(겹쳐 그리지 않음)', () => {
    const wall = { x: 0, y: 0, w: 100, h: 60 };
    expect(placeCallouts([{ key: 'a', ax: 50, ay: 30, w: 90, h: 22, side: 'up', priority: 1 }], [wall], { w: 100, h: 60 })).toHaveLength(0);
  });
});

describe('로트 체결 표식 — 사실만', () => {
  const f = (id: string, side: string, qty: string, at: string | null) => ({ fill_id: id, side, qty, price: '100', occurred_at: at });

  it('첫 매수 = 진입 · 뒤 매수 = 추가 매수 · 남는 매도 = 분할 청산 · 0 이 되는 매도 = 최종 청산', () => {
    const { events, undated } = lotCallouts([
      f('3', 'SELL', '5', '2026-10-03T01:00:00Z'),
      f('1', 'BUY', '10', '2026-10-01T01:00:00Z'),
      f('2', 'BUY', '5', '2026-10-02T01:00:00Z'),
      f('4', 'SELL', '10', '2026-10-04T01:00:00Z'),
      f('5', 'BUY', '3', null),
      f('6', 'HOLD', '3', '2026-10-05T01:00:00Z'),
    ]);
    expect(events.map((e) => e.label)).toEqual(['진입', '추가 매수', '분할 청산', '최종 청산']);
    expect(undated).toBe(1);
    // 서버 side 어휘(BUY · SELL) 밖의 값은 매도로 치지 않고 뺀다.
    expect(lotCallouts([f('7', 'HOLD', '1', '2026-10-05T01:00:00Z')]).unknownSide).toBe(1);
  });
});

describe('그림 저장 형식', () => {
  it('형식이 틀린 항목 · 깨진 JSON 은 버린다', () => {
    const ok = { id: 'a', kind: 'trend', pts: [{ d: '2026-10-01', ts: null, p: 1 }, { d: '2026-10-02', ts: null, p: 2 }] };
    const bad = { id: 'b', kind: 'trend', pts: [{ d: '2026-10-01', ts: null, p: 1 }] };
    expect(parseDrawings(JSON.stringify([ok, bad, { id: 'c', kind: 'circle', pts: [] }]))).toEqual([ok]);
    expect(parseDrawings('{broken')).toEqual([]);
    expect(parseDrawings(null)).toEqual([]);
  });
});

describe('그림 점 → 봉', () => {
  it('일봉은 날짜, 주봉은 그 날이 든 봉, 분봉은 가장 가까운 시각', () => {
    const days = ['2026-10-01', '2026-10-02', '2026-10-05'];
    expect(pointIndex({ d: '2026-10-02', ts: null, p: 1 }, days, null)).toBe(1);
    expect(pointIndex({ d: '2026-10-03', ts: null, p: 1 }, days, null)).toBe(1);
    expect(pointIndex({ d: '2027-01-01', ts: null, p: 1 }, days, null)).toBe(2);
    expect(pointIndex({ d: '2026-10-01', ts: 160, p: 1 }, days, [100, 200, 300])).toBe(1);
  });

  it('자석 = 봉 시 · 고 · 저 · 종 중 가까운 값', () => {
    expect(snapPrice(103.2, { open: '100', high: '105', low: '99', close: '103' })).toBe(103);
  });
});

describe('남은 시간', () => {
  it('1시간 이상 = HH:MM:SS, 미만 = MM:SS, 모름 = null', () => {
    expect(countdownText(3_725_000)).toBe('01:02:05');
    expect(countdownText(65_000)).toBe('01:05');
    expect(countdownText(null)).toBeNull();
    expect(countdownText(-1)).toBeNull();
  });
});
