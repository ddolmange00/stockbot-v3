/**
 * `ui.rs_rotation.v1` 가드(§21.3) — 축 길이·사분면 어휘·표시 전용 가중치 표지·비중 범위를 계약대로 거른다.
 * 서버 골든(`rotation_kr_*`)은 Rust 재생성 뒤 붙는다 — 여기서는 서버 모양 그대로의 손 문서.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRotation } from '../fixtures/index';
import { parseRotation, quadrantStreak, rotationPath } from './atlasRotation';

const axis = ['2026-09-21', '2026-09-22', '2026-09-23', '2026-09-24'];

function doc() {
  return {
    schema: 'ui.rs_rotation.v1',
    snapshot_id: '0123456789abcdef',
    generated_at: '2026-09-26T00:00:00Z',
    source: { kind: 'MATERIALIZED', files: [] },
    data: {
      market: 'KR',
      parent: { kind: 'FIELD', id: 'KR:ELEC', name: '전기·전자' },
      status: 'READY',
      blank_reason: null,
      as_of: '2026-09-24',
      computed_at: '2026-09-26T00:00:00.000000Z',
      benchmark: { instrument_id: 'KOSPI', name: '코스피' },
      weight_basis: { source: 'kis_value_master', as_of: '2026-09-25', rule: 'FIXED_ASOF_CAP', use: 'DISPLAY_ONLY', scan_input: false, note: 'x', pit_source: { dataset: 'analysis/instrument_reference', source_id: 'krx_openapi_daily', status: 'INSUFFICIENT_HISTORY', note: 'x' } },
      params: { ema_fast: 12, ema_slow: 36, momentum_lag: 10, tail_max: 40, published: 120, warmup: 108, gap_restart_after: 5, k_basis: 'TRAILING_252', k_window: 252, k_min_sessions: 60, min_members: 3, days: 4 },
      rule: '…',
      axis,
      k: [0.81, 0.8, null, 0.79],
      parent_level: [100, 101.2, null, 102.5],
      children: [
        {
          kind: 'INSTRUMENT',
          id: '005930',
          code: '005930',
          name: '삼성전자',
          mcap: 4500000,
          share_of_parent_bp: 7353,
          share_blank_reason: null,
          level: null,
          rel: [100, 100.4, null, 101.1],
          ratio: [99.5, 100.2, null, 100.9],
          momentum: [100.4, 101.1, null, 100.7],
          quadrant: ['IMPR', 'LEAD', null, 'LEAD'],
          gaps: [{ from: '2026-09-23', to: '2026-09-23', restarted: false }],
          windows: [5, 20, 60].map((window) => ({ window, return_pct: 1.234, vs_parent_pct: 0.5, blank_reason: null })),
          blank_reason: null,
        },
      ],
      share_coverage: { known: 3, count: 4 },
      truncated: false,
      gaps: [],
    },
  };
}

describe('ui.rs_rotation.v1 가드', () => {
  it('서버 모양을 그대로 읽고 표시 전용 표지를 들고 다닌다', () => {
    const d = parseRotation(doc()).data;
    expect(d.parent).toEqual({ kind: 'FIELD', id: 'KR:ELEC', name: '전기·전자' });
    expect(d.weight_basis).toMatchObject({ rule: 'FIXED_ASOF_CAP', use: 'DISPLAY_ONLY', scan_input: false });
    expect(d.children[0].quadrant).toEqual(['IMPR', 'LEAD', null, 'LEAD']);
    expect(d.k[2]).toBeNull();
    expect(quadrantStreak(d.children[0])).toEqual({ quadrant: 'LEAD', sessions: 1 });
  });

  it('축과 길이가 다른 배열 · 모르는 사분면 · 비중 범위 밖 · days ≠ 축은 계약 오류', () => {
    const short = doc();
    short.data.children[0].ratio = [100, 100];
    expect(() => parseRotation(short)).toThrow(/ratio/);
    const word = doc();
    (word.data.children[0].quadrant as unknown[])[0] = 'STRONG';
    expect(() => parseRotation(word)).toThrow(/quadrant/);
    const share = doc();
    share.data.children[0].share_of_parent_bp = 10_001;
    expect(() => parseRotation(share)).toThrow(/share_of_parent_bp/);
    const days = doc();
    days.data.params.days = 5;
    expect(() => parseRotation(days)).toThrow(/days/);
    const order = doc();
    order.data.axis = [...axis].reverse();
    expect(() => parseRotation(order)).toThrow(/axis/);
  });

  it('요청 주소', () => {
    expect(rotationPath({ market: 'KR', parent: { kind: 'MARKET' } })).toBe('/api/v1/atlas/rotation?market=KR&parent=MARKET');
    expect(rotationPath({ market: 'US', parent: { kind: 'FIELD', id: 'US:Technology|Semiconductors' }, days: 60 })).toBe(
      '/api/v1/atlas/rotation?market=US&parent=FIELD%3AUS%3ATechnology%7CSemiconductors&days=60',
    );
  });
});

describe('Rust 골든(rotation_kr_*)이 가드를 통과한다', () => {
  it('분야 단계 KR:ELEC — 자식 넷, 축 120, k 가 공개 구간 내내 있고 사분면은 서버 어휘', () => {
    const d = parseRotation(fixtureRotation({ market: 'KR', parent: { kind: 'FIELD', id: 'KR:ELEC' } })).data;
    expect(d.status).toBe('READY');
    expect(d.axis.length).toBe(120);
    expect(d.children.map((c) => c.id).sort()).toEqual(['000660', '005930', '042700', '247540']);
    expect(d.k.every((k) => k !== null)).toBe(true);
    expect(d.weight_basis?.scan_input).toBe(false);
    expect(d.children.reduce((n, c) => n + (c.share_of_parent_bp ?? 0), 0)).toBe(10_000);
  });

  it('시장 단계 — 묶음 3 미만 섹터는 사유와 함께 비고, TECH 는 값이 있다', () => {
    const d = parseRotation(fixtureRotation({ market: 'KR', parent: { kind: 'MARKET' } })).data;
    expect(d.axis.length).toBe(60);
    const tech = d.children.find((c) => c.id === 'TECH');
    expect(tech?.blank_reason).toBeNull();
    expect(d.children.some((c) => c.blank_reason?.includes('3 미만'))).toBe(true);
  });
});
