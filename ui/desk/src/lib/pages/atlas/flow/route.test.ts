import { describe, expect, it } from 'vitest';
import { mapFocusPath, mapFocusValue, PAGES, parseMapFocus, tabPath } from '../../../nav';
import { parsePath } from '../../../router.svelte';
import { MAP_VIEWS, mapViewOf } from '../mapView';

const memory = { lastPath: null, lastAnalysis: null };

describe('브리핑 탭 — 흐름·회전은 시장 지도의 보기(2026-10-21 정민님 "시장지도에도 흐름이 있는데 흐름·회전 탭이 왜 또 있지")', () => {
  it('브리핑 서브탭에 흐름·회전이 없다', () => {
    const brief = PAGES.find((p) => p.id === 'brief')!;
    expect(brief.tabs.map((t) => t.id)).not.toContain('flow');
    expect(brief.tabs.map((t) => t.label)).not.toContain('흐름·회전');
    expect(brief.tabs.map((t) => t.id)).toEqual(['today', 'map', 'deriv', 'macro', 'calendar', 'events']);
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

describe('관계망 = 시장 지도 안(2026-11-03 정민님 "관계망 탭을 따로 두지 말고 시장지도에서 종목 눌렀을 때 바로 저 화면으로")', () => {
  it('브리핑 서브탭에 관계망이 없다', () => {
    const brief = PAGES.find((p) => p.id === 'brief')!;
    expect(brief.tabs.map((t) => t.id)).not.toContain('graph');
    expect(brief.tabs.map((t) => t.label)).not.toContain('관계망');
  });

  it('옛 관계망 탭 주소(/brief/graph · /atlas/graph)는 시장 지도의 관계망(지도에서 고른 종목)으로 넘긴다', () => {
    expect(parsePath('/brief/graph', memory)).toEqual({ redirect: '/brief/map?focus=' });
    expect(parsePath('/brief/graph/', memory)).toEqual({ redirect: '/brief/map?focus=' });
    expect(parsePath('/atlas/graph', memory)).toEqual({ redirect: '/brief/map?focus=' });
    // 넘긴 곳은 시장 지도 탭으로 열린다(쿼리는 화면이 읽는다).
    expect(parsePath('/brief/map', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'map', market: null, symbol: null } });
    // 옛 관계망 탭은 시장 · 종목을 경로로 받은 적이 없다 — 그런 주소는 없는 주소 그대로.
    expect(parsePath('/brief/graph/KR', memory)).toEqual({ route: { kind: 'notfound', path: '/brief/graph/KR' } });
  });

  it('주소의 ?focus= → 관계망 중심: 시장:종목 · 빈 값 = 지도에서 고른 종목 · 없음/모르는 모양 = 지도', () => {
    const focusOf = (qs: string) => parseMapFocus(new URLSearchParams(qs).get('focus'));
    expect(focusOf('view=flow&focus=KR:005930&m=kr')).toEqual({ market: 'KR', code: '005930' });
    expect(focusOf('focus=KR%3A005930')).toEqual({ market: 'KR', code: '005930' });
    expect(focusOf('focus=us:NVDA')).toEqual({ market: 'US', code: 'NVDA' });
    expect(focusOf('focus=US:BRK%2FB')).toEqual({ market: 'US', code: 'BRK/B' });
    expect(focusOf('focus=')).toEqual({ market: null, code: null });
    expect(focusOf('view=flow')).toBeNull();
    expect(focusOf('focus=005930')).toBeNull();
    expect(focusOf('focus=JP:7203')).toBeNull();
    expect(focusOf('focus=KR:')).toBeNull();
    expect(focusOf('focus=KR:00 5930')).toBeNull();
  });

  it('관계망 주소 만들기 — 시장 지도 경로 + focus, 읽으면 같은 중심', () => {
    expect(mapFocusPath('KR', '005930')).toBe('/brief/map?focus=KR:005930');
    expect(mapFocusValue('US', 'NVDA')).toBe('US:NVDA');
    const [path, qs] = mapFocusPath('US', 'BRK/B').split('?');
    expect(path).toBe('/brief/map');
    expect(parseMapFocus(new URLSearchParams(qs).get('focus'))).toEqual({ market: 'US', code: 'BRK/B' });
    expect(parsePath(path, memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'map', market: null, symbol: null } });
  });
});
