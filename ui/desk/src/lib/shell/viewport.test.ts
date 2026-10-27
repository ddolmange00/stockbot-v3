/**
 * iOS 26 어긋남 보정(chromeDrift) — 측정한 어긋남만 옮기고, 손가락 확대 · 키보드 · 소수점 흔들림 · 비정상 값은 0.
 * 정민님 10-27 14:53 폰: 머리 · 탭 바가 같은 ≈236px 위로(layout viewport 가 보이는 영역 위에 남음, WebKit 297779 · 312149).
 */
import { describe, expect, it } from 'vitest';
import { KEYBOARD_MIN_PX, chromeDrift, type ViewportProbe } from './viewport.svelte';

const healthy: ViewportProbe = { fixedTop: 0, fixedBottom: 854, vvTop: 0, vvHeight: 854, scale: 1 };

describe('chromeDrift', () => {
  it('어긋남이 없으면 0', () => {
    expect(chromeDrift(healthy)).toEqual({ top: 0, bottom: 0 });
  });

  it('보이는 영역이 아래로 남으면(offsetTop) 위 · 아래 층을 그만큼 내린다 — 10-27 폰', () => {
    expect(chromeDrift({ ...healthy, vvTop: 236 })).toEqual({ top: 236, bottom: 236 });
  });

  it('높이만 어긋나면(innerHeight ≠ visualViewport.height, 키보드 닫은 뒤 24px) 아래 층만 옮긴다', () => {
    expect(chromeDrift({ ...healthy, fixedBottom: 830 })).toEqual({ top: 0, bottom: 24 });
    expect(chromeDrift({ ...healthy, fixedBottom: 878 })).toEqual({ top: 0, bottom: -24 });
  });

  it('손가락 확대 중에는 옮기지 않는다(고정 층은 원래 layout viewport 에 붙는다)', () => {
    expect(chromeDrift({ ...healthy, vvTop: 300, vvHeight: 427, scale: 2 })).toEqual({ top: 0, bottom: 0 });
  });

  it('키보드가 올라온 동안에는 옮기지 않는다(탭 바가 키보드 위로 따라 오르지 않게)', () => {
    expect(chromeDrift({ ...healthy, vvTop: 120, vvHeight: 854 - KEYBOARD_MIN_PX - 1 })).toEqual({ top: 0, bottom: 0 });
    // 경계 바로 안쪽(주소창 접힘 차이 정도)은 키보드가 아니다.
    expect(chromeDrift({ ...healthy, vvHeight: 854 - KEYBOARD_MIN_PX })).toEqual({ top: 0, bottom: -KEYBOARD_MIN_PX });
  });

  it('2px 미만 흔들림은 0, 반올림한 정수 px', () => {
    expect(chromeDrift({ ...healthy, vvTop: 1.4 })).toEqual({ top: 0, bottom: 0 });
    expect(chromeDrift({ ...healthy, vvTop: 23.6 })).toEqual({ top: 24, bottom: 24 });
  });

  it('비정상 값(NaN · Infinity)은 옮기지 않는다', () => {
    expect(chromeDrift({ ...healthy, vvTop: Number.NaN })).toEqual({ top: 0, bottom: 0 });
    expect(chromeDrift({ ...healthy, fixedBottom: Number.POSITIVE_INFINITY })).toEqual({ top: 0, bottom: 0 });
  });
});
