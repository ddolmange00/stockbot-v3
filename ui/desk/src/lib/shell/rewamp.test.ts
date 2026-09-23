/**
 * RewampUI 이식 계산(plan/UI.md §4.1 부제 해독 · §4.2 T3 테이프 · T2 검색 캡슐) — 명세 수치가 코드에 그대로인지.
 */
import { describe, expect, it } from 'vitest';
import {
  SCRAMBLE_GLYPHS,
  SCRAMBLE_STEP_MS,
  TAPE_MAX_RATE,
  capsuleInset,
  clampRate,
  dragRate,
  scrambleFrame,
  searchPanelBox,
  springSettled,
  springStep,
  wheelImpulse,
} from './rewamp';

const SUB = 'STOCK TRADING DESK';

/** 고정 난수열(재현 가능). */
function rng(seed = 7): () => number {
  let s = seed;
  return () => {
    s = (s * 16807) % 2147483647;
    return (s - 1) / 2147483646;
  };
}

describe('부제 해독(§4.1)', () => {
  it('글자당 50ms, 18글자 → 900ms 에 완성(600–1,500ms 창)', () => {
    expect(SCRAMBLE_STEP_MS).toBe(50);
    expect(scrambleFrame(SUB, 899, rng()).done).toBe(false);
    const end = scrambleFrame(SUB, 900, rng());
    expect(end).toEqual({ text: SUB, done: true });
  });

  it('왼쪽부터 확정, 공백은 처음부터 공백, 무작위 글자는 대문자·숫자만', () => {
    const random = rng(42);
    for (const elapsed of [0, 49, 50, 260, 480, 610, 850]) {
      const { text } = scrambleFrame(SUB, elapsed, random);
      const fixed = Math.floor(elapsed / 50);
      expect(text).toHaveLength(SUB.length);
      for (let i = 0; i < SUB.length; i++) {
        if (SUB[i] === ' ') expect(text[i]).toBe(' ');
        else if (i < fixed) expect(text[i]).toBe(SUB[i]);
        else expect(SCRAMBLE_GLYPHS).toContain(text[i]);
      }
    }
  });

  it('난수 경계(1에 가까운 값)에서도 글자 집합 밖으로 나가지 않는다', () => {
    const { text } = scrambleFrame('AB', 0, () => 0.9999999999);
    expect(text).toBe('99');
  });
});

describe('테이프 속도 결합(§4.2 T3)', () => {
  it('최대 6배(역방향 포함)로 자른다', () => {
    expect(TAPE_MAX_RATE).toBe(6);
    expect(clampRate(9)).toBe(6);
    expect(clampRate(-9)).toBe(-6);
    expect(dragRate(-36 * 3, 36)).toBe(3); // 왼쪽으로 끌면 앞으로 3배
    expect(dragRate(36 * 2, 36)).toBe(-2); // 오른쪽으로 끌면 거꾸로
    expect(wheelImpulse(100)).toBeCloseTo(1.5);
  });

  it('스프링 400·50 은 튐 없이 기본 흐름으로 돌아온다(프레임 간격과 무관)', () => {
    for (const frameMs of [7, 16.7, 33]) {
      let s = { x: 6, v: 0 };
      let min = Infinity;
      let frames = 0;
      while (!springSettled(s, 1) && frames < 2000) {
        s = springStep(s, 1, frameMs / 1000);
        min = Math.min(min, s.x);
        frames++;
      }
      expect(springSettled(s, 1)).toBe(true);
      expect(min).toBeGreaterThanOrEqual(1 - 1e-3); // 목표 아래로 넘어가지 않음
      // 과감쇠(감쇠비 1.25): 느린 모드 시상수 0.1s → 속도까지 1e-3 안으로 약 1.1s.
      expect(frames * frameMs).toBeLessThan(1500);
    }
  });

  it('마우스가 위에 있으면 정지(0)로 복귀', () => {
    let s = { x: -4, v: 0 };
    for (let i = 0; i < 120; i++) s = springStep(s, 0, 1 / 60);
    expect(springSettled(s, 0)).toBe(true);
  });
});

describe('검색 캡슐 펼침(§4.2 T2 · P-14)', () => {
  const capsule = { left: 230, top: 10, width: 300, height: 36 };

  it('데스크톱: 캡슐 왼쪽 고정, 폭 640px', () => {
    expect(searchPanelBox(capsule, 1440, false)).toEqual({ left: 230, top: 10, width: 640 });
  });

  it('좁은 창에서는 오른쪽 여백 16px 안으로', () => {
    expect(searchPanelBox(capsule, 800, false)).toEqual({ left: 230, top: 10, width: 554 });
  });

  it('폰: 전폭(좌우 8px)', () => {
    expect(searchPanelBox({ left: 300, top: 8, width: 36, height: 36 }, 390, true)).toEqual({ left: 8, top: 8, width: 374 });
  });

  it('첫 장면의 clip-path 는 캡슐이 차지하던 영역', () => {
    const panel = { left: 230, top: 10, width: 640, height: 420 };
    expect(capsuleInset(panel, capsule)).toEqual([0, 340, 384, 0]);
    const phonePanel = { left: 8, top: 8, width: 374, height: 600 };
    expect(capsuleInset(phonePanel, { left: 300, top: 8, width: 36, height: 36 })).toEqual([0, 46, 564, 292]);
  });
});
