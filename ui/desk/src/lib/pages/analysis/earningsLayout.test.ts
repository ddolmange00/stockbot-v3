import { describe, expect, it } from 'vitest';
import { BAR, GAP, LINE, labelWidth, layoutBars, PLOT } from './earningsLayout';

const boxes = (l: ReturnType<typeof layoutBars>, gi: number, texts: string[]) =>
  l.labels[gi].map((b, i) => ({ x0: b.x - labelWidth(texts[i]) / 2, x1: b.x + labelWidth(texts[i]) / 2, y0: b.y, y1: b.y + LINE }));

describe('earnings bars layout', () => {
  it('labels sit above their bars and never overlap each other', () => {
    const texts = ['216B', '130B', '113B'];
    const l = layoutBars([[216e9, 130.5e9, 113e9]], [texts]);
    expect(l.zero).toBe(PLOT);
    const b = boxes(l, 0, texts);
    for (let i = 0; i < 3; i++) {
      const top = l.bars[0][i].top as number;
      expect(b[i].y1).toBeLessThanOrEqual(top);
      for (let j = i + 1; j < 3; j++) {
        const xo = b[i].x0 < b[j].x1 && b[j].x0 < b[i].x1;
        const yo = b[i].y0 < b[j].y1 && b[j].y0 < b[i].y1;
        expect(xo && yo).toBe(false);
      }
    }
    // 가장 높은 막대 위 이름표가 영역 위로 나간 만큼 head.
    expect(l.head).toBeGreaterThanOrEqual(-Math.min(...b.map((x) => x.y0)));
  });

  it('wide KRW labels stagger instead of colliding, and clear neighbouring bars', () => {
    const texts = ['−1,624억', '1,624억', '1,600억'];
    const l = layoutBars([[-162.4e9, 162.4e9, 160e9]], [texts]);
    const b = boxes(l, 0, texts);
    expect(l.labels[0][0].below).toBe(true);
    expect(b[1].y1 <= b[2].y0 || b[2].y1 <= b[1].y0).toBe(true);
    // 가운데 이름표가 덮는 오른쪽 막대 위로.
    const x2 = 2 * (BAR + GAP);
    if (b[1].x1 > x2) expect(b[1].y1).toBeLessThanOrEqual(l.bars[0][2].top as number);
    expect(l.foot).toBeGreaterThan(0);
  });

  it('a missing value keeps a dash slot on the axis', () => {
    const l = layoutBars([[10, null, 5]], [['10', '—', '5']]);
    expect(l.bars[0][1].top).toBeNull();
    expect(l.labels[0][1].y).toBeLessThan(l.zero);
  });
});
