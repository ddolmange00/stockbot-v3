/**
 * 증권사 모양 캔들의 폭 규칙(정민님 10-19 "봉이 뚱뚱함") — 몸통은 봉 칸의 약 65 %, 꼬리와 홀짝이 같아 가운데, 봉 사이 빈칸 ≥ 1 장치 픽셀,
 * 꼬리는 1 CSS 픽셀(장치 픽셀 정수 배), 확대하면 몸통이 칸을 따라 커진다.
 */
import { describe, expect, it } from 'vitest';
import { candleWidths } from './chartCandles';

describe('candleWidths', () => {
  it('몸통은 칸을 따라 커지고 봉 사이에 빈칸이 남는다', () => {
    let last = 0;
    for (const spacing of [3, 4, 6, 8, 12, 20, 40]) {
      for (const hpr of [1, 1.25, 1.5, 2]) {
        const { body, wick } = candleWidths(spacing, hpr);
        const slot = Math.floor(spacing * hpr);
        expect(slot - body, `spacing ${spacing} dpr ${hpr}`).toBeGreaterThanOrEqual(1);
        expect((body - wick) % 2, 'wick centred in the body').toBe(0);
        expect(wick).toBe(Math.max(1, Math.floor(hpr)));
        expect(body / (spacing * hpr)).toBeLessThanOrEqual(0.75);
      }
      const { body } = candleWidths(spacing, 1);
      expect(body).toBeGreaterThanOrEqual(last);
      last = body;
    }
  });

  it('보통 확대(칸 8px)에서 몸통 5px · 빈칸 3px, 2배 화면은 장치 픽셀로 그 두 배', () => {
    expect(candleWidths(8, 1)).toEqual({ body: 5, wick: 1 });
    expect(candleWidths(8, 2)).toEqual({ body: 10, wick: 2 });
  });

  it('칸이 아주 좁으면 꼬리 한 줄, 이상한 비율은 1 로', () => {
    expect(candleWidths(1, 1)).toEqual({ body: 1, wick: 1 });
    expect(candleWidths(0, 1)).toEqual({ body: 1, wick: 1 });
    expect(candleWidths(8, Number.NaN)).toEqual({ body: 5, wick: 1 });
  });
});
