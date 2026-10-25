/**
 * 작업 차트 세로 범위 — 같은 보기는 사람이 맞춘 범위 유지, 다른 시간틀 = 옮겨서 자동, 다른 종목 = 자동. 주문 선은 그림 칸 안에서만 잡는다.
 */
import { describe, expect, it } from 'vitest';
import {
  AXIS_MIN_COEFF,
  DOUBLE_TAP_MS,
  axisDragSpan,
  beginAxisDrag,
  instrumentOf,
  orderLineAt,
  scaleIntent,
  tapAfterRelease,
} from './chartScale';

describe('가격축 끌기 = 세로 늘이기 · 줄이기', () => {
  // 칸 높이 501px(pad = 100px), 보이는 범위 100–200(가운데 150), 칸 한가운데(아래에서 250px)를 누른다.
  const drag = beginAxisDrag({ from: 100, to: 200 }, 251, 501)!;

  it('움직이지 않으면 범위 그대로', () => {
    expect(axisDragSpan(drag, 251)).toEqual({ from: 100, to: 200 });
  });

  it('위로 끌면 가운데를 지킨 채 범위가 좁아진다(봉이 길어짐)', () => {
    const s = axisDragSpan(drag, 101);
    expect((s.from + s.to) / 2).toBeCloseTo(150, 9);
    // 아래에서 250 → 400px: (250 + 100) / (400 + 100) = 0.7
    expect(s.to - s.from).toBeCloseTo(70, 9);
  });

  it('아래로 끌면 가운데를 지킨 채 범위가 넓어진다(봉이 짧아짐)', () => {
    const s = axisDragSpan(drag, 401);
    expect((s.from + s.to) / 2).toBeCloseTo(150, 9);
    // 아래에서 250 → 100px: (250 + 100) / (100 + 100) = 1.75
    expect(s.to - s.from).toBeCloseTo(175, 9);
  });

  it('칸 밖으로 끌어도 아래 끝에서 멈추고, 위로는 바닥 배수까지만 좁아진다', () => {
    expect(axisDragSpan(drag, 900)).toEqual(axisDragSpan(drag, 501));
    const tight = beginAxisDrag({ from: 100, to: 200 }, 500, 501)!;
    const s = axisDragSpan(tight, -10_000);
    expect(s.to - s.from).toBeCloseTo(100 * AXIS_MIN_COEFF, 9);
    expect((s.from + s.to) / 2).toBeCloseTo(150, 9);
  });

  it('끌기는 언제나 처음 범위에서 다시 센다 — 갔다가 돌아오면 원래 범위', () => {
    axisDragSpan(drag, 50);
    axisDragSpan(drag, 480);
    expect(axisDragSpan(drag, 251)).toEqual({ from: 100, to: 200 });
  });

  it('범위 · 높이를 쓸 수 없으면 끌기를 시작하지 않는다', () => {
    expect(beginAxisDrag(null, 10, 500)).toBeNull();
    expect(beginAxisDrag({ from: 200, to: 100 }, 10, 500)).toBeNull();
    expect(beginAxisDrag({ from: 100, to: 100 }, 10, 500)).toBeNull();
    expect(beginAxisDrag({ from: Number.NaN, to: 100 }, 10, 500)).toBeNull();
    expect(beginAxisDrag({ from: 100, to: 200 }, 10, 0)).toBeNull();
    expect(beginAxisDrag({ from: 100, to: 200 }, Number.NaN, 500)).toBeNull();
  });

  it('잘못된 높이 값이 와도 범위를 망가뜨리지 않는다', () => {
    expect(axisDragSpan(drag, Number.NaN)).toEqual({ from: 100, to: 200 });
  });
});

describe('가격축 두 번 누르기 = 자동 범위로', () => {
  const t0 = { t: 1000, x: 700, y: 200 };

  it('가까운 두 톡이면 두 번 누르기, 그 뒤 세 번째 톡은 새로 센다', () => {
    const first = tapAfterRelease(null, t0, 0);
    expect(first).toEqual({ double: false, next: t0 });
    const second = tapAfterRelease(first.next, { t: 1000 + DOUBLE_TAP_MS, x: 705, y: 210 }, 3);
    expect(second).toEqual({ double: true, next: null });
    expect(tapAfterRelease(second.next, { t: 1400, x: 700, y: 200 }, 0).double).toBe(false);
  });

  it('너무 늦거나 먼 두 번째 톡은 새 첫 톡', () => {
    expect(tapAfterRelease(t0, { t: 1000 + DOUBLE_TAP_MS + 1, x: 700, y: 200 }, 0).double).toBe(false);
    expect(tapAfterRelease(t0, { t: 1100, x: 700, y: 260 }, 0).double).toBe(false);
  });

  it('끌기였던 손은 톡이 아니다 — 끌고 바로 누른 손이 범위를 되돌리지 않는다', () => {
    expect(tapAfterRelease(t0, { t: 1100, x: 700, y: 200 }, 40)).toEqual({ double: false, next: null });
  });
});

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
