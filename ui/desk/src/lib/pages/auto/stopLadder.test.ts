/** 진입가 E · 무효선 X · 하드 손절 H 사다리(정민님 10-13) — 값은 서버 그대로, 간격만 정확히. */
import { describe, expect, it } from 'vitest';
import { BEFORE_ENTRY, STOP_LINES, stopLadder, subDecimal } from './stopLadder';

describe('무효선 X · 하드 손절 H', () => {
  it('E > X > H 순서, 이름과 한 줄 설명이 둘을 가른다', () => {
    const { steps } = stopLadder({ entry: '1050', x: '995', h: '980' });
    expect(steps.map((s) => [s.key, s.price])).toEqual([['E', '1050'], ['X', '995'], ['H', '980']]);
    expect(STOP_LINES.X.name).toBe('무효선 X — 종가 기준');
    expect(STOP_LINES.H.name).toBe('하드 손절 H — 장중 즉시');
    expect(STOP_LINES.X.note).toContain('종가로 깨면');
    expect(STOP_LINES.H.note).toContain('1R = 평단 − H');
    expect(BEFORE_ENTRY).toContain('후보가 무효화');
  });

  it('사이 간격 = 서버 값끼리 정확한 뺄셈 · 위쪽 가격 대비 %', () => {
    const { gaps } = stopLadder({ entry: '1050', x: '995', h: '980' });
    expect(gaps).toEqual([
      { from: 'E', to: 'X', amount: '55', pct: '5.2%' },
      { from: 'X', to: 'H', amount: '15', pct: '1.5%' },
    ]);
    expect(stopLadder({ entry: '31200', x: '30300', h: '29759.4230' }).gaps[1].amount).toBe('540.5770');
  });

  it('X 가 없는 옛 모형은 X 칸과 두 간격이 null(지어내지 않음)', () => {
    const l = stopLadder({ entry: '1050', x: null, h: '980' });
    expect(l.steps[1].price).toBeNull();
    expect(l.gaps.every((g) => g.amount === null && g.pct === null)).toBe(true);
  });

  it('10진 뺄셈', () => {
    expect(subDecimal('1.05', '0.3')).toBe('0.75');
    expect(subDecimal('100', '100.5')).toBe('-0.5');
    expect(subDecimal('x', '1')).toBeNull();
  });
});
