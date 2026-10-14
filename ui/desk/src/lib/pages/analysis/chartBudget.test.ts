import { describe, expect, it } from 'vitest';
import type { Bar } from '../../data/instrument';
import type { Level } from './CandleChart.svelte';
import { mergeNearLevels } from './chartBudget';

const bar = (date: string, low: string, high: string): Bar => ({ date, open: low, high, low, close: high, volume: 1, turnover: null, quality: 'HEALTHY' });
// 005930 6개월 범위(189,200 – 374,500) · 차트 높이 400px → 18px ≈ 8,339원.
const BARS = [bar('2026-04-06', '189200', '200000'), bar('2026-06-19', '360000', '374500')];
const lv = (key: string, price: string, label: string, tone: Level['tone']): Level => ({ key, price, label, tone });

describe('mergeNearLevels — 같은 가격대 표지는 하나로(명세 문제 1)', () => {
  it('245,091 의 가치 영역 아래 · 위 매물대 아래 는 한 표지, 멀리 떨어진 340,105 는 따로', () => {
    const out = mergeNearLevels(
      [
        lv('ref:vp_val', '245091', '가치 영역 아래 245,091', 'ref'),
        lv('ref:supply_zone_lo', '245091', '위 매물대 아래 245,091', 'ref'),
        lv('ref:vp_vah', '340105', '가치 영역 위 340,105', 'ref'),
      ],
      BARS,
      400,
    );
    expect(out).toHaveLength(2);
    expect(out[1].label).toBe('가치 영역 아래 245,091 · 위 매물대 아래 245,091');
  });

  it('묶음의 선 성격·가격·열쇠 앞부분은 가장 무거운 레벨(손절 > 진입 > … > 참고)', () => {
    const out = mergeNearLevels([lv('ref:prior_low', '249500', '전일 저가 249,500', 'ref'), lv('A:stop', '246000', '손절 246,000', 'stop')], BARS, 400);
    expect(out).toHaveLength(1);
    expect(out[0].tone).toBe('stop');
    expect(out[0].price).toBe('246000');
    expect(out[0].key.startsWith('A:stop')).toBe(true);
  });

  it('봉이 없거나 레벨이 하나면 그대로', () => {
    const one = [lv('ref:vp_poc', '270242', '거래 집중 270,242', 'ref')];
    expect(mergeNearLevels(one, BARS, 400)).toEqual(one);
    expect(mergeNearLevels([...one, ...one], null, 400)).toHaveLength(2);
  });
});
