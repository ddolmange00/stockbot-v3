/** 주문 창 가격 눈금의 표지 놓기(정민님 10-19 시안) — x 는 가격 비례, 같은 쪽 이름표가 겹치면 둘째 줄. */
import { describe, expect, it } from 'vitest';
import { placeMarks, scaleOf, type Mark } from './priceRuler';

const m = (key: string, price: number, side: 'up' | 'down', label = key): Mark => ({ key, price, label, tone: 'stop', side });

describe('가격 눈금', () => {
  it('낮은 값부터, 양 끝은 여백 안', () => {
    const p = placeMarks([m('b', 200, 'up'), m('a', 100, 'down')], [], 352);
    expect(p.map((x) => x.key)).toEqual(['a', 'b']);
    expect(p[0].x).toBe(16);
    expect(p[1].x).toBe(336);
  });

  it('같은 쪽 이름표가 겹치면 둘째 줄, 다른 쪽은 서로 상관없음', () => {
    const p = placeMarks([m('손절1', 100, 'down'), m('손절2', 101, 'down'), m('익절', 101, 'up'), m('멀리', 300, 'down')], [], 352);
    const row = (k: string) => p.find((x) => x.key === k)?.row;
    expect(row('손절1')).toBe(0);
    expect(row('손절2')).toBe(1);
    expect(row('익절')).toBe(0);
    expect(row('멀리')).toBe(0);
  });

  it('범위는 표지 없는 가격(지금 · 평단)도 넣는다', () => {
    const s = scaleOf([m('a', 100, 'up')], [200], 352);
    expect(s?.(200)).toBe(336);
    expect(placeMarks([], [], 352)).toEqual([]);
  });
});
