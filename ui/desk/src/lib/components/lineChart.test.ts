/**
 * 공용 선 차트의 좌표 규칙 — 값 없는 날은 끊김(0 으로 이어 그리지 않음), 눈금은 값 범위를 감싼다, 올림 위치는 가장 가까운 날.
 */
import { describe, expect, it } from 'vitest';
import { extent, linePath, nearestIndex, unionX, xLabelIndexes, yScale } from './lineChart';

describe('linePath', () => {
  const xs = ['d1', 'd2', 'd3', 'd4', 'd5'];
  const px = (i: number) => i * 10;
  const py = (v: number) => 100 - v;

  it('값 없는 날에서 선을 끊고, 홀로 남은 점은 점으로 그린다', () => {
    const { d, dots } = linePath(
      [
        { x: 'd1', y: 1 },
        { x: 'd2', y: 2 },
        { x: 'd3', y: null },
        { x: 'd4', y: 4 },
        { x: 'd5', y: null },
      ],
      xs,
      px,
      py,
    );
    expect(d).toBe('M0.0 99.0 L10.0 98.0');
    expect(dots).toEqual([[30, 96]]);
  });

  it('이 선에 없는 날(다른 선의 날짜)은 끊지 않고 건너뛴다 · NaN 은 값 없음', () => {
    const { d, dots } = linePath(
      [
        { x: 'd1', y: 1 },
        { x: 'd3', y: 3 },
        { x: 'd4', y: Number.NaN },
      ],
      xs,
      px,
      py,
    );
    expect(d).toBe('M0.0 99.0 L20.0 97.0');
    expect(dots).toEqual([]);
  });
});

describe('축 · 올림', () => {
  it('눈금은 값 범위를 감싸고 사람이 읽는 간격', () => {
    const s = yScale(0, 2055);
    expect(s.lo).toBeLessThanOrEqual(0);
    expect(s.hi).toBeGreaterThanOrEqual(2055);
    expect(s.ticks).toEqual([0, 1000, 2000, 3000]);
  });

  it('평평한 선(값 하나)도 위아래로 연다 — 0 나누기 없음', () => {
    const s = yScale(11, 11);
    expect(s.lo).toBeLessThan(11);
    expect(s.hi).toBeGreaterThan(11);
  });

  it('범위 · x 합집합은 값 있는 점만 · 문자열 순', () => {
    const series = [
      { id: 'a', label: 'a', points: [{ x: '2026-09-02', y: 5 }, { x: '2026-09-01', y: null }] },
      { id: 'b', label: 'b', points: [{ x: '2026-09-03', y: -2 }] },
    ];
    expect(extent(series)).toEqual({ lo: -2, hi: 5 });
    expect(unionX(series)).toEqual(['2026-09-01', '2026-09-02', '2026-09-03']);
    expect(extent([{ id: 'c', label: 'c', points: [{ x: 'x', y: null }] }])).toBeNull();
  });

  it('올린 위치 → 가장 가까운 날(범위 밖은 끝 날) · 이름표는 처음과 끝을 포함', () => {
    expect(nearestIndex(0, 5, 40, 400)).toBe(0);
    expect(nearestIndex(40 + 160, 5, 40, 400)).toBe(2);
    expect(nearestIndex(9999, 5, 40, 400)).toBe(4);
    const labels = xLabelIndexes(42, 800);
    expect(labels[0]).toBe(0);
    expect(labels.at(-1)).toBe(41);
  });
});
