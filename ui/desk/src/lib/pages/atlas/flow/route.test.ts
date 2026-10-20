import { describe, expect, it } from 'vitest';
import { parsePath } from '../../../router.svelte';

const memory = { lastPath: null, lastAnalysis: null };

describe('흐름 지도 진입 주소(§5.7.2 — 2026-10-21 정보구조 v2: 브리핑 · 흐름·회전)', () => {
  it('/brief/flow/:market 와 /brief/flow/:market/:이름 은 흐름·회전 서브탭으로 연다', () => {
    expect(parsePath('/brief/flow/KR', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'flow', market: 'KR', symbol: null } });
    expect(parsePath('/brief/flow/us', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'flow', market: 'US', symbol: null } });
    expect(parsePath(`/brief/flow/KR/${encodeURIComponent('전기·전자')}`, memory)).toEqual({
      route: { kind: 'page', page: 'brief', tab: 'flow', market: 'KR', symbol: '전기·전자' },
    });
  });

  it('옛 지도 주소(/atlas/map/:market(/:이름))는 같은 자리로 넘긴다', () => {
    expect(parsePath('/atlas/map/KR', memory)).toEqual({ redirect: '/brief/flow/KR' });
    const name = encodeURIComponent('전기·전자');
    expect(parsePath(`/atlas/map/KR/${name}`, memory)).toEqual({ redirect: `/brief/flow/KR/${name}` });
  });

  it('맨 주소는 그대로, 모르는 시장은 없는 주소', () => {
    expect(parsePath('/brief/flow', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'flow', market: null, symbol: null } });
    expect(parsePath('/brief/flow/JP', memory)).toEqual({ route: { kind: 'notfound', path: '/brief/flow/JP' } });
    expect(parsePath('/brief/graph/KR', memory)).toEqual({ route: { kind: 'notfound', path: '/brief/graph/KR' } });
    expect(parsePath('/atlas/graph/KR', memory)).toEqual({ route: { kind: 'notfound', path: '/atlas/graph/KR' } });
  });
});
