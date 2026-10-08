import { describe, expect, it } from 'vitest';
import { parsePath } from '../../../router.svelte';

const memory = { lastPath: null, lastAnalysis: null };

describe('흐름 지도 진입 주소(§5.7.2)', () => {
  it('/atlas/map/:market 와 /atlas/map/:market/:이름 은 시장 지도 서브탭으로 연다', () => {
    expect(parsePath('/atlas/map/KR', memory)).toEqual({ route: { kind: 'page', page: 'atlas', tab: 'map', market: 'KR', symbol: null } });
    expect(parsePath('/atlas/map/us', memory)).toEqual({ route: { kind: 'page', page: 'atlas', tab: 'map', market: 'US', symbol: null } });
    expect(parsePath(`/atlas/map/KR/${encodeURIComponent('전기·전자')}`, memory)).toEqual({
      route: { kind: 'page', page: 'atlas', tab: 'map', market: 'KR', symbol: '전기·전자' },
    });
  });

  it('기존 주소는 그대로, 모르는 시장은 없는 주소', () => {
    expect(parsePath('/atlas/map', memory)).toEqual({ route: { kind: 'page', page: 'atlas', tab: 'map', market: null, symbol: null } });
    expect(parsePath('/atlas/map/JP', memory)).toEqual({ route: { kind: 'notfound', path: '/atlas/map/JP' } });
    expect(parsePath('/atlas/graph/KR', memory)).toEqual({ route: { kind: 'notfound', path: '/atlas/graph/KR' } });
  });
});
