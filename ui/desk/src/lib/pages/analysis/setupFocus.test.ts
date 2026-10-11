/**
 * 셋업 검색 행 → 종목분석 차트 강조(plan/UI.md §5.3 셋업) — 그 종목에서만, 키는 차트 겹침과 같은 `setupKey`, 다른 종목이면 잊고,
 * 셋업 겹침이 꺼져 있으면 켠다.
 */
import { beforeEach, describe, expect, it } from 'vitest';
import { overlayPrefs, toggleOverlay } from './overlayPrefs.svelte';
import { setupFocus } from './setupFocus.svelte';

const A2 = { setup: 'A2_BOX_BREAKOUT', timing: 'T2' };

describe('setupFocus', () => {
  beforeEach(() => setupFocus.clear());

  it('고른 종목에서만 — 키는 setupKey, 이름은 용어집 말', () => {
    setupFocus.set('KR', '005930', A2);
    expect(setupFocus.of('KR', '005930')).toEqual({ market: 'KR', symbol: '005930', key: 'A2_BOX_BREAKOUT_T2', name: '박스 돌파(장중 진입선 돌파)' });
    expect(setupFocus.of('KR', '000660')).toBeNull();
    expect(setupFocus.of('US', '005930')).toBeNull();
  });

  it('같은 종목이면 남고 다른 종목이면 잊는다 · 해제', () => {
    setupFocus.set('KR', '005930', A2);
    setupFocus.retain('KR', '005930');
    expect(setupFocus.of('KR', '005930')).not.toBeNull();
    setupFocus.retain('KR', '000660');
    expect(setupFocus.target).toBeNull();
    setupFocus.set('KR', '005930', A2);
    setupFocus.clear();
    expect(setupFocus.target).toBeNull();
  });

  it('셋업 겹침이 꺼져 있으면 켠다(명세 "셋업 겹침 켬"), 켜져 있으면 그대로', () => {
    if (overlayPrefs.setups) toggleOverlay('setups');
    setupFocus.set('KR', '005930', A2);
    expect(overlayPrefs.setups).toBe(true);
    setupFocus.set('KR', '005930', A2);
    expect(overlayPrefs.setups).toBe(true);
  });
});
