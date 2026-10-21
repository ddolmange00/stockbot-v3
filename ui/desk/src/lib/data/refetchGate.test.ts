import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { RefetchGate } from './refetchGate';

describe('RefetchGate — 주제 재조회 최소 간격', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(0);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('invalidate 가 2.7초마다 와도 5초에 한 번만 받고, 사이에 온 것은 하나로 모아 간격이 차면 받는다', () => {
    const gate = new RefetchGate<'auto' | 'news'>((k) => (k === 'auto' ? 5_000 : 2_000));
    const runs: number[] = [];
    const run = () => runs.push(Date.now());
    expect(gate.request('auto', run)).toBe('now');
    // invalidate at 2 700, 5 400, 8 100, 10 800, 13 500
    for (let i = 0; i < 5; i++) {
      vi.advanceTimersByTime(2_700);
      gate.request('auto', run);
    }
    vi.advanceTimersByTime(10_000);
    // 0 → 5 000 → 10 000 → 15 000(13 500 의 요청이 모임) — 2.7초마다 5번이 아니라 5초 간격
    expect(runs).toEqual([0, 5_000, 10_000, 15_000]);
    for (let i = 1; i < runs.length; i++) expect(runs[i] - runs[i - 1]).toBeGreaterThanOrEqual(5_000);
  });

  it('간격이 지난 주제는 곧바로 받고, 주제마다 따로 센다', () => {
    const gate = new RefetchGate<'a' | 'b'>(() => 2_000);
    const got: string[] = [];
    expect(gate.request('a', () => got.push('a'))).toBe('now');
    expect(gate.request('b', () => got.push('b'))).toBe('now');
    vi.advanceTimersByTime(2_500);
    expect(gate.request('a', () => got.push('a2'))).toBe('now');
    expect(got).toEqual(['a', 'b', 'a2']);
  });

  it('예약 중 다시 오면 모이고(coalesced), 지금 받은 조회(started)는 예약을 지운다', () => {
    const gate = new RefetchGate<'a'>(() => 2_000);
    const got: number[] = [];
    gate.request('a', () => got.push(1));
    expect(gate.request('a', () => got.push(2))).toBe('deferred');
    expect(gate.request('a', () => got.push(3))).toBe('coalesced');
    gate.started('a');
    vi.advanceTimersByTime(5_000);
    expect(got).toEqual([1]);
    vi.advanceTimersByTime(1);
    expect(gate.request('a', () => got.push(4))).toBe('now');
    expect(got).toEqual([1, 4]);
  });
});
