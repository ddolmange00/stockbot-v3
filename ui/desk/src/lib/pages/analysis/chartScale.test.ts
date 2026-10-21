/**
 * 작업 차트 세로 범위 — 같은 보기는 사람이 맞춘 범위 유지, 다른 시간틀 = 옮겨서 자동, 다른 종목 = 자동. 주문 선은 그림 칸 안에서만 잡는다.
 */
import { describe, expect, it } from 'vitest';
import { instrumentOf, orderLineAt, scaleIntent } from './chartScale';

describe('세로 범위 처리', () => {
  it('같은 보기의 실시간 갱신은 범위를 그대로 둔다', () => {
    expect(scaleIntent('KR/005930/D1/reg', 'KR/005930/D1/reg', 300)).toBe('keep');
  });

  it('같은 종목의 다른 시간틀 · 장외 포함 전환은 자동으로 되돌리며 옮긴다', () => {
    expect(scaleIntent('KR/005930/D1/reg', 'KR/005930/M5/reg', 300)).toBe('ease');
    expect(scaleIntent('US/AAPL/M1/reg', 'US/AAPL/M1/ext', 300)).toBe('ease');
  });

  it('다른 종목 · 첫 그리기 · 열쇠 없는 차트는 자동으로', () => {
    expect(scaleIntent('KR/005930/D1/reg', 'KR/000660/D1/reg', 300)).toBe('reset');
    expect(scaleIntent('KR/005930/D1/reg', 'US/005930/D1/reg', 300)).toBe('reset');
    expect(scaleIntent(null, 'KR/005930/D1/reg', 0)).toBe('reset');
    expect(scaleIntent('KR/005930/D1/reg', 'KR/005930/W1/reg', 0)).toBe('reset');
    expect(scaleIntent(null, null, 60)).toBe('reset');
  });

  it('종목 = 열쇠 앞 두 마디', () => {
    expect(instrumentOf('KR/005930/D1/reg')).toBe('KR/005930');
    expect(instrumentOf(null)).toBeNull();
  });
});

describe('주문 선 잡기', () => {
  const lines = [
    { key: 'leg:0', y: 200 },
    { key: 'estop:0', y: 260 },
    { key: 'off', y: null },
  ];

  it('그림 칸 안에서 선 가까이 누르면 가장 가까운 선', () => {
    expect(orderLineAt(lines, 300, 203, 700, 400, 6)).toBe('leg:0');
    expect(orderLineAt(lines, 300, 257, 700, 400, 6)).toBe('estop:0');
  });

  it('가격축 위(그림 칸 오른쪽)에서는 선과 같은 높이여도 잡지 않는다 — 축 끌기', () => {
    expect(orderLineAt(lines, 700, 200, 700, 400, 6)).toBeNull();
    expect(orderLineAt(lines, 760, 201, 700, 400, 6)).toBeNull();
  });

  it('가격 칸 아래(아래 칸 · 시간축)와 먼 자리는 잡지 않는다', () => {
    expect(orderLineAt([{ key: 'tp', y: 450 }], 300, 450, 700, 400, 6)).toBeNull();
    expect(orderLineAt(lines, 300, 230, 700, 400, 6)).toBeNull();
  });
});
