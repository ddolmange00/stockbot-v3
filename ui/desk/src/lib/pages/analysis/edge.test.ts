/**
 * 조건부 빈도(MEA-16) — 서버 `edge_stats` 가드와 존 호버 문장 틀. 비율은 N·신뢰구간 없이 절대 보이지 않는다.
 */
import { describe, expect, it } from 'vitest';
import { parseEdgeStats } from '../../data/edge';
import { edgeZoneLines, rateText } from './edge';

const est = (over: Record<string, unknown> = {}) => ({
  n: 41,
  hits: 28,
  n_eff: 33.4,
  clusters: 30,
  rate: 0.6829,
  ci_lo: 0.5225,
  ci_hi: 0.8053,
  status: 'OK',
  ...over,
});

const group = (over: Record<string, unknown> = {}) => ({
  kind: 'ZONE_RETEST',
  side: 'BULL',
  condition: 'FIRST',
  instruments: 1,
  events: 44,
  fails: 9,
  timeouts: 4,
  ambiguous: 1,
  censored: 2,
  overall: est(),
  halves: [est({ n: 20 }), est({ n: 21 })],
  stable: true,
  recent_from: '2025-10-01',
  recent: est({ n: 12, hits: 7, n_eff: 12, rate: 0.5833, ci_lo: 0.3195, ci_hi: 0.8067, status: 'LOW_SAMPLE' }),
  bars_to_hit: { p25: 1, p50: 2, p75: 4 },
  bars_to_fail: null,
  ...over,
});

const stats = (over: Record<string, unknown> = {}) =>
  parseEdgeStats(
    {
      rule_version: 'edge-stats.2026-10-03.1',
      event_rule: 'edge-events.2026-10-03.1',
      role: 'OBSERVE_ONLY',
      rule: '…',
      params: { horizon_bars: 10, target_atr: 1.0 },
      self: { scope: 'INSTRUMENT', groups: [group()], blank_reason: null },
      market: {
        scope: 'MARKET',
        as_of: '2026-10-02',
        groups: [group({ instruments: 2747, overall: est({ n: 22100, hits: 9336, n_eff: 1184.9, rate: 0.4225, ci_lo: 0.3946, ci_hi: 0.4508 }) })],
        blank_reason: null,
      },
      zones: [
        { zone_id: 'z3', kind: 'ZONE_RETEST', side: 'BULL', condition: 'FIRST', ordinal: 1, blank_reason: null },
        { zone_id: 'z1', kind: 'ZONE_RETEST', side: 'BULL', condition: null, blank_reason: '첫 종가 이탈 뒤의 존' },
      ],
      blank_reason: null,
      ...over,
    },
    '$.edge_stats',
  );

describe('edge stats', () => {
  it('writes every rate with its sample and interval', () => {
    const lines = edgeZoneLines(stats(), 'z3');
    expect(lines[0]).toBe(
      '지지 첫 리테스트 → 10봉 안 1 ATR 반등 먼저 · 이 종목 68% (N=41·유효 33, CI 52–81%) · 시장 42% (N=22,100·유효 1,184, CI 39–45%)',
    );
    expect(lines[1]).toContain('시장(2026-10-02 기준) 전후반 일치');
    expect(lines[1]).toContain('최근 250세션 58% (N=12, CI 32–81%) · 표본 적음');
    expect(lines.join(' ')).toMatch(/관측 전용/);
  });

  it('never shows a rate the server did not estimate', () => {
    expect(rateText(stats()!.self!.groups[0].overall)).toMatch(/^68% \(N=41/);
    const s = stats({ self: { scope: 'INSTRUMENT', groups: [group({ overall: est({ n: 7, hits: 5, n_eff: 7, rate: null, ci_lo: null, ci_hi: null, status: 'NO_ESTIMATE' }) })], blank_reason: null } });
    expect(edgeZoneLines(s, 'z3')[0]).toContain('이 종목 표본 부족(N=7)');
    // A rate without its interval is dropped by the guard.
    const bad = stats({ self: { scope: 'INSTRUMENT', groups: [group({ overall: est({ ci_lo: null }) })], blank_reason: null } });
    expect(bad!.self!.groups[0].overall.rate).toBeNull();
    expect(edgeZoneLines(bad, 'z3')[0]).toContain('이 종목 표본 부족(N=41)');
  });

  it('says why a zone is outside the rule, and why the market is missing', () => {
    expect(edgeZoneLines(stats(), 'z1')).toEqual(['조건부 빈도 — 첫 종가 이탈 뒤의 존']);
    expect(edgeZoneLines(stats(), 'z9')).toEqual([]);
    const s = stats({ market: { scope: 'MARKET', groups: [], blank_reason: '시장 단면 통계 미산출' } });
    expect(edgeZoneLines(s, 'z3')[0]).toContain('시장 통계 없음(시장 단면 통계 미산출)');
    expect(parseEdgeStats(null, '$')).toBeNull();
  });
});
