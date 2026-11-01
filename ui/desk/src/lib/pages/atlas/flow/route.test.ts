import { describe, expect, it } from 'vitest';
import { PAGES, tabPath } from '../../../nav';
import { parsePath } from '../../../router.svelte';
import { MAP_VIEWS, mapViewOf } from '../mapView';

const memory = { lastPath: null, lastAnalysis: null };

describe('브리핑 탭 — 흐름·회전은 시장 지도의 보기(2026-10-21 정민님 "시장지도에도 흐름이 있는데 흐름·회전 탭이 왜 또 있지")', () => {
  it('브리핑 서브탭에 흐름·회전이 없다', () => {
    const brief = PAGES.find((p) => p.id === 'brief')!;
    expect(brief.tabs.map((t) => t.id)).not.toContain('flow');
    expect(brief.tabs.map((t) => t.label)).not.toContain('흐름·회전');
    expect(brief.tabs.map((t) => t.id)).toEqual(['today', 'map', 'graph', 'deriv', 'macro', 'calendar', 'events']);
    expect(tabPath('brief', 'map')).toBe('/brief/map');
  });

  it('옛 /brief/flow 주소는 시장 지도의 흐름 보기로 넘긴다(시장 · 섹터 이름 그대로)', () => {
    expect(parsePath('/brief/flow', memory)).toEqual({ redirect: '/brief/map?view=flow' });
    expect(parsePath('/brief/flow/KR', memory)).toEqual({ redirect: '/brief/map/KR?view=flow' });
    const name = encodeURIComponent('전기·전자');
    expect(parsePath(`/brief/flow/KR/${name}`, memory)).toEqual({ redirect: `/brief/map/KR/${name}?view=flow` });
  });

  it('/brief/map/:market 와 /brief/map/:market/:이름 은 시장 지도 탭으로 연다', () => {
    expect(parsePath('/brief/map/KR', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'map', market: 'KR', symbol: null } });
    expect(parsePath('/brief/map/us', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'map', market: 'US', symbol: null } });
    expect(parsePath(`/brief/map/KR/${encodeURIComponent('전기·전자')}`, memory)).toEqual({
      route: { kind: 'page', page: 'brief', tab: 'map', market: 'KR', symbol: '전기·전자' },
    });
  });

  it('옛 지도 주소(/atlas/map/:market(/:이름))는 흐름 보기로 넘긴다', () => {
    expect(parsePath('/atlas/map/KR', memory)).toEqual({ redirect: '/brief/map/KR?view=flow' });
    const name = encodeURIComponent('전기·전자');
    expect(parsePath(`/atlas/map/KR/${name}`, memory)).toEqual({ redirect: `/brief/map/KR/${name}?view=flow` });
  });

  it('맨 주소는 그대로, 모르는 시장은 없는 주소', () => {
    expect(parsePath('/brief/map', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'map', market: null, symbol: null } });
    expect(parsePath('/brief/map/JP', memory)).toEqual({ route: { kind: 'notfound', path: '/brief/map/JP' } });
    expect(parsePath('/brief/graph/KR', memory)).toEqual({ route: { kind: 'notfound', path: '/brief/graph/KR' } });
    expect(parsePath('/atlas/graph/KR', memory)).toEqual({ route: { kind: 'notfound', path: '/atlas/graph/KR' } });
  });

  it('시장 지도 보기는 둘 — 지도 · 흐름(로테이션은 흐름의 표시 전환)', () => {
    expect(MAP_VIEWS.map((v) => v.id)).toEqual(['map', 'flow']);
    expect(MAP_VIEWS.map((v) => v.label)).toEqual(['지도', '흐름']);
  });

  it('보기 고르기 — 주소 ?view= 가 먼저, 흐름 진입 주소(시장이 든 주소)는 흐름, 그다음 기억한 보기, 옛 로테이션 기억은 흐름', () => {
    expect(mapViewOf('flow', null, false)).toBe('flow');
    expect(mapViewOf('map', 'flow', true)).toBe('map');
    expect(mapViewOf(null, null, true)).toBe('flow');
    expect(mapViewOf(null, 'flow', false)).toBe('flow');
    expect(mapViewOf(null, 'rotation', false)).toBe('flow');
    expect(mapViewOf(null, 'junk', false)).toBe('map');
    expect(mapViewOf('junk', null, false)).toBe('map');
  });
});
