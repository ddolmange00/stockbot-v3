/** 시장 지도 → 관계망 전환(2026-11-03 시안 A) — FLIP 기하 · 퍼짐 시간 · 모션 줄이기 갈래(DOM 없이). */
import { describe, expect, it } from 'vitest';
import { bloomTiming, flip, flipTransform, ghostFrames, meetSide, morphPlan, MOTION, rowDelay, shapeFrames, type Box } from './morph';

const bubble: Box = { x: 600, y: 400, w: 88, h: 88 }; // 지도의 종목 원(반지름 44)
const center: Box = { x: 300, y: 250, w: 34, h: 34 }; // 관계망 가운데 노드(반지름 17)

describe('FLIP — 시작 상자 → 끝 상자', () => {
  it('끝 자리에 놓인 요소를 시작 상자처럼: 가운데끼리의 차 · 넓이 비', () => {
    const d = flip(bubble, center);
    expect(d.dx).toBe(644 - 317);
    expect(d.dy).toBe(444 - 267);
    expect(d.sx).toBeCloseTo(88 / 34);
    expect(d.sy).toBeCloseTo(88 / 34);
    expect(flipTransform(bubble, center)).toBe(`translate(327px, 177px) scale(${88 / 34}, ${88 / 34})`);
  });

  it('같은 상자면 제자리 · 크기 1, 거꾸로 뒤집으면 크기는 역수 · 이동은 반대', () => {
    expect(flip(center, center)).toEqual({ dx: 0, dy: 0, sx: 1, sy: 1 });
    const there = flip(bubble, center);
    const back = flip(center, bubble);
    expect(back.dx).toBe(-there.dx);
    expect(back.dy).toBe(-there.dy);
    expect(back.sx * there.sx).toBeCloseTo(1);
  });

  it('크기 0 끝 상자는 크기를 바꾸지 않는다(0 나눗셈 없음)', () => {
    expect(flip(bubble, { x: 10, y: 10, w: 0, h: 0 })).toMatchObject({ sx: 1, sy: 1 });
  });

  it('대역 키프레임 — 틀은 시작 가운데에서 제자리로(이동만), 출발 모양은 끝 크기로 · 도착 모양은 시작 크기에서, 바꿔 끼기는 투명도', () => {
    const f = ghostFrames(bubble, center);
    expect(f.wrap[0].transform).toBe('translate(327px, 177px)');
    expect(f.wrap.at(-1)!.transform).toBe('translate(0px, 0px)');
    // 출발 모양(원 넓이 88) — 1 에서 끝 크기(34/88)로, 처음엔 보이고 끝엔 사라진다.
    expect(f.src[0]).toMatchObject({ transform: 'scale(1, 1)', opacity: 1 });
    expect(f.src.at(-1)).toMatchObject({ transform: `scale(${34 / 88}, ${34 / 88})`, opacity: 0 });
    // 도착 모양(노드 넓이 34) — 시작 크기(88/34)에서 1 로, 처음엔 숨고 끝엔 보인다.
    expect(f.dst[0]).toMatchObject({ transform: `scale(${88 / 34}, ${88 / 34})`, opacity: 0 });
    expect(f.dst.at(-1)).toMatchObject({ transform: 'scale(1, 1)', opacity: 1 });
    // 크기 · 자리는 transform, 나머지는 opacity 뿐(넓이 · 위치 속성 없음).
    for (const k of [...f.wrap, ...f.src, ...f.dst]) for (const p of Object.keys(k)) expect(['transform', 'opacity', 'offset']).toContain(p);
  });
});

describe('이웃 퍼짐 · 목록 줄 시간', () => {
  it('엇갈림 12ms, 전체(마지막 지연 + 길이)는 300ms 안 — 이웃이 많으면 엇갈림을 줄이고 하나는 180ms 이상', () => {
    for (const n of [1, 2, 5, 11, 12, 30, 72]) {
      const t = bloomTiming(n);
      expect(t.stagger).toBeLessThanOrEqual(MOTION.stagger);
      expect(t.duration).toBeGreaterThanOrEqual(MOTION.bloomMin - 1e-9);
      expect(t.stagger * Math.max(0, n - 1) + t.duration).toBeLessThanOrEqual(MOTION.bloom + 1e-9);
    }
    expect(bloomTiming(5)).toEqual({ stagger: 12, duration: 300 - 48 });
  });

  it('목록 줄은 18ms 씩, 앞 12줄까지만 엇갈린다', () => {
    expect(rowDelay(0)).toBe(0);
    expect(rowDelay(3)).toBe(54);
    expect(rowDelay(12)).toBe(216);
    expect(rowDelay(40)).toBe(216);
  });

  it('UI 300ms 상한 — 가운데로 옮겨 가는 320ms 하나만 예외, 시작 크기는 0.9 이상', () => {
    expect(MOTION.move).toBe(320);
    for (const ms of [MOTION.fade, MOTION.bloom, MOTION.row, MOTION.chrome, MOTION.out, MOTION.reduce]) expect(ms).toBeLessThanOrEqual(300);
    expect(MOTION.from).toBeGreaterThanOrEqual(0.9);
  });
});

describe('전환 갈래 — 모션 줄이기 · 못 돌림 · 누른 원 유무', () => {
  it('돌릴 수 없으면(첫 진입 · 새로고침 · 숨은 탭) 바로', () => {
    expect(morphPlan({ animate: false, reduced: false, from: bubble, to: center })).toEqual({ kind: 'instant' });
    expect(morphPlan({ animate: false, reduced: true, from: bubble, to: center })).toEqual({ kind: 'instant' });
  });

  it('모션 줄이기 = 움직임 없이 150ms 교차 페이드(대역 비행 없음)', () => {
    expect(morphPlan({ animate: true, reduced: true, from: bubble, to: center })).toEqual({ kind: 'fade', ms: 150 });
  });

  it('누른 원과 가운데 노드를 둘 다 재면 대역이 옮겨 가고, 하나라도 없으면 제자리에서 피어남만', () => {
    expect(morphPlan({ animate: true, reduced: false, from: bubble, to: center })).toEqual({ kind: 'morph', flight: true });
    expect(morphPlan({ animate: true, reduced: false, from: null, to: center })).toEqual({ kind: 'morph', flight: false });
    expect(morphPlan({ animate: true, reduced: false, from: bubble, to: null })).toEqual({ kind: 'morph', flight: false });
    expect(morphPlan({ animate: true, reduced: false, from: { x: 0, y: 0, w: 0, h: 0 }, to: center })).toEqual({ kind: 'morph', flight: false });
  });
});

describe('트리맵 종목 칸 → 가운데 노드 원(모양이 바뀌는 대역)', () => {
  const tile: Box = { x: 100, y: 120, w: 400, h: 225 }; // 큰 종목 칸(가로로 긴 직사각형)
  const node: Box = { x: 700, y: 500, w: 34, h: 34 };
  const scaleOf = (t: unknown) => {
    const m = /^scale\(([^,]+), ([^)]+)\)$/.exec(String(t));
    if (!m) throw new Error(`scale 아님: ${String(t)}`);
    return [Number(m[1]), Number(m[2])];
  };

  it('만나는 정사각형 = 두 크기(넓이의 제곱근)의 기하 평균 — 칸과 원 사이', () => {
    const m = meetSide(tile, node);
    expect(m).toBeCloseTo(Math.sqrt(300 * 34));
    expect(m).toBeLessThan(Math.sqrt(400 * 225));
    expect(m).toBeGreaterThan(34);
    expect(meetSide(node, node)).toBeCloseTo(34);
    expect(meetSide(tile, node)).toBeCloseTo(meetSide(node, tile));
  });

  it('틀은 칸 가운데에서 원 자리로 옮겨 간다(이동만)', () => {
    const f = shapeFrames(tile, node);
    expect(f.wrap[0].transform).toBe(`translate(${300 - 717}px, ${232.5 - 517}px)`);
    expect(f.wrap.at(-1)!.transform).toBe('translate(0px, 0px)');
  });

  it('칸 층: 제 크기 → 0.45 에서 정사각형(가로 · 세로 따로) → 끝에 원 크기, 보이다가 사라진다', () => {
    const f = shapeFrames(tile, node);
    const m = meetSide(tile, node);
    expect(scaleOf(f.src[0].transform)).toEqual([1, 1]);
    const meet = f.src.find((k) => k.offset === 0.45)!;
    const [sx, sy] = scaleOf(meet.transform);
    expect(400 * sx).toBeCloseTo(m);
    expect(225 * sy).toBeCloseTo(m);
    const [ex, ey] = scaleOf(f.src.at(-1)!.transform);
    expect(400 * ex).toBeCloseTo(34);
    expect(225 * ey).toBeCloseTo(34);
    expect(f.src[0].opacity).toBe(1);
    expect(f.src.at(-1)!.opacity).toBe(0);
  });

  it('원 층: 정사각형에서 늘 같은 비(타원 아님)로 제 크기까지, 숨었다가 나타난다', () => {
    const f = shapeFrames(tile, node);
    const m = meetSide(tile, node);
    for (const k of f.dst.filter((k) => k.transform !== undefined)) {
      const [x, y] = scaleOf(k.transform);
      expect(x).toBeCloseTo(y);
    }
    expect(34 * scaleOf(f.dst[0].transform)[0]).toBeCloseTo(m);
    expect(scaleOf(f.dst.at(-1)!.transform)).toEqual([1, 1]);
    expect(f.dst[0].opacity).toBe(0);
    expect(f.dst.at(-1)!.opacity).toBe(1);
  });

  it('바꿔 끼는 구간이 겹친다(빈 장면 없음) · 속성은 transform · opacity 뿐', () => {
    const f = shapeFrames(tile, node);
    const srcGone = f.src.find((k) => k.opacity === 0)!.offset!;
    const dstStart = f.dst.filter((k) => k.opacity === 0).at(-1)!.offset!;
    expect(dstStart).toBeLessThan(srcGone);
    for (const k of [...f.wrap, ...f.src, ...f.dst]) for (const p of Object.keys(k)) expect(['transform', 'opacity', 'offset']).toContain(p);
  });

  it('거꾸로(원 → 칸)도 같은 식 — 끝에서 칸 층이 칸 크기 그대로', () => {
    const f = shapeFrames(node, tile);
    const [ex, ey] = scaleOf(f.dst.at(-1)!.transform);
    expect([ex, ey]).toEqual([1, 1]);
    const [sx, sy] = scaleOf(f.src.at(-1)!.transform);
    expect(34 * sx).toBeCloseTo(400);
    expect(34 * sy).toBeCloseTo(225);
    expect(flip(node, tile).dx).toBe(-flip(tile, node).dx);
  });
});
